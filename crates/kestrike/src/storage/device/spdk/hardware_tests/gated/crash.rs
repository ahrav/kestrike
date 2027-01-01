//! The four commands of a crash with device writes outstanding on the gated owner. `fill` sends the cycle's pattern
//! to the instant its start was armed with, or whole beside an instant of the capture pass, which it relays none of;
//! `kill` ends the owner's unit by SIGKILL, `reuse` refills behind the
//! next start until the recorded ranges are covered, and `check` judges the cycle. Behind a start that was armed
//! with `late` the same commands run the exercise of a completion that arrives after its timeout, with the two
//! commands of `late` between them. In the form `killed` of that exercise the first tenure's `reuse` asks for
//! the owner's record with a refill in flight, prints the instant at the record that names a write outstanding,
//! goes on refilling until a call of its pass ends with an error of the channel, which the kill leaves, and
//! states the cycle's form only behind such an end.
//! The relay of `fill` also serves the cell's `fill` behind a gated owner's hold at a state of a fill
//! ([`held_fill`]), which prints the `INSTANT` line alone.
//!
//! Invariants:
//!
//! - STANDING-FIRST: `fill` and `check` run the cell's standing fill and check through the seams those take, and
//!   `kill` runs the standing stop's own parts, its lock, its wait, its release and its final scan, over units
//!   that kill. `check` hands the standing check a publisher, so that check writes no report.
//! - TAKEOVER-BEHIND: for a cycle that a takeover's word arms, `check` applies [`Taken::ruled`] behind every rule
//!   below that gives a report and a verdict, and publishes that ruling's report as its one report. The report then
//!   holds the takeover's records also where these rules pass the standing report through, and a verdict that holds here
//!   can still be withheld there or fail as `check:overwrite`, `check:readback` or, where the former is on another host,
//!   by a rule on that host's records. A cycle that these rules refuse with
//!   no verdict has the takeover's records in its report and none of the takeover's rules.
//! - ONE-BOUNDARY: the standing check reads the boundary record once and leaves it to `check` as it judged by it. The
//!   takeover's rules and the report take that reading, and `check` prints the standing check's lines `INVALIDATED` behind
//!   its own verdict. So no report states another boundary than the one that its verdict rests on.
//! - ONE-REPORT: `check` holds the standing check's report in memory and publishes at most one report under
//!   the final name `cell-check.<ordinal>`, behind its own judgment: the standing bytes for a cycle it passes
//!   through; the report as the crash's rules return it for a cycle they judge, with its `result` or with none;
//!   the standing report with the refusal under `refused` where a standing failure stands ahead of a refusal;
//!   the standing report with a null `result` for a cycle it refuses ahead of those rules; and none where the
//!   standing check exits above 0 or the start that check judged is unknown. No entry of this `check` stands
//!   under the final name between the standing check's return and that publication, so a `check` that ends
//!   there leaves none, and a report that this `check` leaves under the final name is one it judged whole.
//!   `check` takes the ledger's lock over from the standing check and holds it from that check's read of the
//!   ledger to the publication, on every way out that publishes: no two `check` commands of a state directory
//!   publish at one time, and the crash's rules judge the ledger that the standing check read, with that
//!   check's own refills, and open it no second time. The rules of [`ruled`] read that ledger as it stood
//!   ahead of the rows of those refills, so that no row of the standing check backs a refill of a pass.
//! - PASS-THROUGH: [`Relay`] and [`Tap`] hand each request to the connection they hold and return its reply
//!   unchanged, in the order they were asked.
//! - INSTANT-IN-FLIGHT: the watcher of `fill` prints the instant only where it took [`Noted::word`]. It takes the
//!   word only behind a request of an act that the fill wrote whole, for a record that it read ahead of the fill's
//!   wait for the relay or inside the limit of that wait. The first call that ends with no acknowledgment and the
//!   fill's own end, at the end of that wait or ahead of it, each close the word where it is open, and it is set
//!   once. A connection vouches for the whole write where it runs the hook of [`Call::called`] behind that write
//!   alone, as the cell's does.
//! - ROW-BEHIND-ACK: the stream of `fill` and the refills of `reuse` append a ledger row only behind the owner's
//!   acknowledgment under the open record's session. `reuse` and `check`, whose cell's check refills a key
//!   that missed, each exit 2 ahead of their connection where the session of the last start's open wrote an
//!   act of the pattern and the ledger lacks an act of the pattern: no refill is sent in the tenure of a fill
//!   that did not end whole. A refill that the owner answers with no acknowledgment
//!   takes no row, also where a `reuse` behind `late` goes on past it.
//! - ONE-ATTEMPT: `reuse` runs once behind one start, and a `reuse` that ends ahead of its reservation spends
//!   no attempt. At its
//!   head, ahead of the ledger's opening, `reuse` exits 2 and changes no entry where a reservation
//!   (`cell-reuse-attempt.<ordinal>`) or a reuse record of the last start stands ([`spent`]): a record that
//!   stands ends the attempt in the reservation's words, whatever it names. It reserves its attempt on disk
//!   ([`attempted`]) under the ledger's lock, behind its dial and its second look at the last start and
//!   right ahead of its first request. A pass that ends ahead of its reservation sent nothing: it publishes
//!   no reuse record, and the same start can be asked again. A pass over no filled key sends nothing either:
//!   it dials no owner, reserves nothing and publishes no record. A pass whose connection says that it wrote
//!   no request whole takes
//!   its reservation away under the ledger's lock and publishes no record. An ending behind a written request, and one that the
//!   connection does not tell from it, keeps the reservation and publishes the record. A pass that ended
//!   between its reservation and its record, as one that a signal cut does, leaves its reservation and no
//!   reuse record, and `check`
//!   says so ([`cut_short`]): at whichever start up to the judged one the pass ran, the cycle is no result
//!   unless a failure stands, which then reads with those words under `refused`. Only an absent entry at the
//!   reuse record's name reads as no record: a lookup of that name that fails otherwise is the refusal of
//!   its start. A pass at an earlier start
//!   can have read the one answer that showed a loss, which the next owner then serves right.
//! - NO-RESULT: where the judged start stands behind no interrupted start and was given no instant, `check`
//!   reads the reuse record of every start of the cycle up to it whose open was accepted and, where the listing
//!   of those records and
//!   each of them reads, none of them names a hit with other bytes and none carries a miss that fails a standing
//!   verdict that holds, passes the standing check's lines through
//!   and publishes the standing report as that check handed it; a listing that fails is a refusal of the
//!   judgment there as it is behind an
//!   interruption, and so is a record of them that cannot be read, or that is no record of its kind, where no
//!   other record proves such a hit.
//!   A reuse record names such a hit only where it is its start's own: behind an interrupted start as that
//!   start's records admit it, and behind none, in the pattern's own tenure and behind a clean stop, as the
//!   record that `reuse` writes there, which names no earlier start and no range. A reuse record is a
//!   start's own only where one pass of `reuse` can write it: it lists the keys it read, each once and each a
//!   filled key of the ledger's rows ahead of its own first count, which alone its pass could read, names
//!   its misses and its
//!   hit with other bytes among them, and ends on a miss only where it read every filled key. One rule holds
//!   those keys at the record's admission and at the charge of its misses, behind an interrupted start and
//!   behind none: a key that a later row first filled admits no record, a miss of a key that a later round
//!   invalidated is admitted, and a hit of a key whose last row ahead of the pass is an invalidation is no
//!   read. A first count that takes in a row of a later session than that of the record's own start is
//!   refused, since the pass ran ahead of each such row. A refused record that names a hit or a miss is unread
//!   evidence, and its cycle is no result unless a failure stands without it. The keys are read from the bytes
//!   of the ledger that the standing check holds, so a ledger that
//!   has left its name changes nothing of them; a record that carries a miss to judge is a refusal there,
//!   since its judgment reads the rows under that name. A miss that a record at a start behind no interrupted start
//!   names is judged where no start below that start was interrupted, the pattern's own tenure among them,
//!   by what its pass could read, the ledger's rows ahead of the record's own `pass`. Where the key's last
//!   act among those rows is a fill under the record's own session, which one accepted open alone names,
//!   the miss fails there as a
//!   carried miss does, also at that start's own `check` and whatever a later recovery serves
//!   ([`unserved_alone`]). Where those rows show the key as filled by an earlier session, or under a
//!   session that two accepted opens name, the cycle is no result: a later open may rightly load less than
//!   a clean stop settled, and no record of this check proves what the cache owed at that open. Behind an
//!   older interruption no rule judges the misses of such a record: it is held to the keys that its pass
//!   could read and to the exercise's
//!   count of keys, and where it names an earlier start or a range, or those rules refuse it, the miss that it
//!   names is unread and the cycle is no result, at the judged start as at a start below it. A miss that the
//!   reuse record of an earlier recovery names is carried to the `check` of each later start and judged at the
//!   recovery that read it, by the rules of that recovery's own `check`: where a rule withholds a result
//!   there, or the ready record of that recovery's start names another workload than the judged cycle's or
//!   does not read, the later cycle is no result; where the miss fails there, a standing verdict that holds reads
//!   `check:missed-fill`, and that failure stands ahead of each refusal of the judged start, behind an
//!   interruption and behind none, an
//!   instant it was given among them, as the two standing failures below do (PROVEN-MISS). A cycle is
//!   no result, whatever the
//!   standing verdict reads, where the start that the standing check judged is unknown, where the cycle's last
//!   start is another one, and, wherever `check` judges, where the standing report is not the judged start's
//!   own. Behind that attribution two standing failures stand
//!   ahead of every rule and every refusal that withholds a result: where the standing verdict reads `check:1`
//!   or `check:2`, or a reuse record of the cycle that is its start's own names a hit with other bytes, `check`
//!   prints `RESULT` with that failure (`check:1` beside such a hit) whatever the judged start's instant, an
//!   owner's record, the reuse record's ownership, the ledger's rows against a record and the two counts of
//!   missed fills read. With
//!   neither, `check` prints `RESULT` only for a cycle whose records it can place, and then leaves the standing
//!   verdict as it reads unless `check:missed-fill` fails a verdict that holds. Such a cycle is no result,
//!   unless a miss that the rules counted stands ahead of the refusal (PROVEN-MISS), where
//!   the judged start was given an instant and has no interrupted start; where an interrupted start of the cycle was armed at an
//!   instant of the capture pass; where the interrupted start was armed
//!   with an instant and its owner left no record, or the record shows that the instant was not reached, a
//!   stream whose last act the ledger holds among them; where the reuse left a recorded range uncovered, or
//!   states a coverage that no refill row of its own start's session backs; where
//!   the reuse record or an owner's record is refused or is not the judged cycle's own; where the hold's
//!   record of the start that wrote the pattern's rows names another act in flight than the pattern's first
//!   act with no ledger row, an invalidation; where that hold's record names no act in flight and counts more
//!   acknowledged acts than its session has rows, the ledger lacks an act of the pattern and a reuse record or
//!   a check report stands at that start's own ordinal, so the acknowledgment beyond the rows can be a refill
//!   whose row was lost; where the record of the start that wrote the pattern's rows, a hold's or an answer
//!   to an ask, counts one acknowledged act more than its session has rows and the pattern's first act with
//!   no ledger row is an invalidation that no hold's record of that start names as in flight, so the owner
//!   acknowledged an invalidation that left no row, and no miss fails; where an interrupted
//!   start opened under the session of another accepted open of the cycle, a clean start's and the judged
//!   start's among them; where a ledger row stands under a session that no accepted open of the cycle up to the
//!   judged start names; where an interrupted session holds rows and left no record, or its rows
//!   cannot be placed against its record's acknowledged acts; where the record of an interrupted start whose
//!   fill served no instant is an answer that counts fewer owed acts than its session holds rows of the
//!   pattern, so that it lowers no debt ([`lowered`]); where the ledger has left its name; and where
//!   the two counts of missed fills differ.
//!   The cycle also yields no result if a start that stopped cleanly before the latest interruption
//!   shares its session with another accepted open of the cycle: every row of that session binds the recovery.
//! - PROVEN-MISS: where the rules count a miss that fails, from the ledger's rows, the sessions of the
//!   accepted opens and what each interrupted start's record counts as owed ([`misses`]), no other record's
//!   fault, absence or disagreement takes that failure away. `check` prints the failing `RESULT`, and the
//!   report states beside it, under `refused`, what else could not be read: a reuse record that does not read
//!   or is refused, a coverage that no row backs, an instant that was not reached, an interrupted session
//!   that left no record, an answer that counts fewer owed acts than its session holds rows ([`lowered`]), behind `late` the rules on the owner's record and the settle record, a settle record or an armed
//!   record of the judged start that does not read, a record of that start's checks that does not read
//!   ([`Missed`]), and on the
//!   carried road a later record that was not read. One rule, [`beside`], holds this on each road that
//!   counts misses: [`ruled`], [`unserved`], [`changed`] and [`judged`]. The count shows a miss only where
//!   the rules that place the rows it reads name nothing ([`misplaced`]), the two counts of missed fills
//!   agree, the ledger stands under its name and the pattern's first act with no row is placed
//!   ([`unplaced`], [`in_flight`]). Under one of those the cycle stays no result, and it is not silent: its
//!   words count the filled keys that missed at the standing check's first read, and the report lists them
//!   under `missed_unattributed`, as the report of a cycle that is refused ahead of these rules does. A miss
//!   that an earlier recovery's record carries was judged by that recovery's records, and it stands ahead of
//!   each refusal at the judged start. What shows no miss keeps its refusal: a cycle with no such miss and
//!   a record that was not read is no result, as before. The rules of a point ([`super::point::ruled`])
//!   still withhold a result ahead of a miss that these rules counted.
//! - LATE-ORDER: the late order is one branch of [`ruled`], taken where the interrupted start that the judged
//!   start stands behind was armed with `late`; for every other instant no line of the order above changes. A
//!   hit with other bytes and a standing failure of rule 2 stand first, as for every cycle. Then the rules on
//!   the records cut, the owner's record and the settle record among them, and such a cycle is no result. Then
//!   a failing judgment that read a valid record prints its failing `RESULT`. Then the rules of the event cut
//!   ([`late_completion::unreached`]'s precondition of the form and [`unfilled`]), and such a cycle is no result. Any
//!   other cycle passes. So `ok` true shows a cycle that reached its event, and a failing `RESULT` shows a
//!   failure the cycle read, whether it reached its event or not. A standing check that ends ahead of its report, at a
//!   read with no answer, as at a bare error, at a refill of its own that ends with an error or with no
//!   acknowledgment, or at any other end, a connection that fails among them,
//!   exits 1 and judges nothing; where a hit with other bytes, or a hit at a version that the ledger's last
//!   invalidation of its key covers, was read ahead of
//!   that end, or a reuse record of the cycle names a hit with other bytes or carries a miss that fails at
//!   the recovery that read it, [`unfinished`] prints a failing
//!   `RESULT` of the gated check's own and a report that says the
//!   scan did not finish. Behind a refused open of the judged start a scan that finished reads `check:open`
//!   from the standing check, which names the open ahead of its rules on a hit's bytes: [`judged`] holds the
//!   hits that the tap kept of such a scan to the same two rules, so such a hit fails the cycle with `check:1`
//!   or `check:2` and the report names its key; where the record that says whether the start behind that open
//!   was armed with `late` is refused, it holds them to neither rule and says so on the error stream. One
//!   standing exit of 1 stays that exit, with no `RESULT` and no further
//!   write: the one behind a scan that finished, where that check could not hand its report on. A
//!   standing check that exits 2 refused the state directory or an input ahead of every read: the gated check
//!   then prints no `RESULT`, writes no report and exits 2, whatever a reuse record names.
//! - LATE-MARKS: a late cycle has three marks on its interrupted start: an armed record that names `late`, the
//!   counts of `late` in the owner's record, and a settle record. A cycle in which the armed record or the
//!   counts stand without the other two is no result and is never graded by the rules of another instant or of
//!   none; that holds as well for a judged start that was given no instant and stands behind no interrupted
//!   start while a start of the cycle holds one of those two marks ([`late_marked`]). A settle record is read
//!   only behind an armed record of `late`: `settle` refuses every other start, so a settle record beside no
//!   such armed record changes no reading.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::cell::binding::{Binder, Host};
use super::super::cell::boundary::{INVALIDATED, Record as Marked};
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{
    self, Seen, Var, last_open, outside_state, own_euid, stated_as, told,
};
use super::super::cell::device::no_iommu_allowed;
use super::super::cell::exercise::{
    Exercise, Started, USAGE, accepted_opens, acted, clean, end_status, in_host_time, last_start,
    opening as opened, ordinals, record_name, reserved, resolved, unbound,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{BOUNDS, Book, LEDGER, Ledger, Line, refusal};
use super::super::cell::measure::{clock_us, inside, marked, tagged};
use super::super::cell::ops::{Op, Request, key_bytes};
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::{
    Arm, Composition, Opening, admitted as cold_admitted, covered as invalidation_covers, follows,
    unwritten,
};
use super::super::cell::said::Deferred;
use super::super::cell::state;
use super::super::cell::tools::{Clock, Printed, hex, sha256_of};
use super::super::cell::units::{
    Live, Stopped, Systemd, Units, ended, loaded_another, ready_state,
};
use super::commands::{demanded, usage};
use super::hold::{Removed, WRITES};
use super::instant::Instant as State;
use super::instants::{self, Armed, Given, Instant, Record, SECOND, recorded};
use super::late_completion::{self, Settled};
use super::takeover::{self, Form, Taken, Taking};

/// The kind of the record that reserves a start's one attempt of `reuse`, `cell-reuse-attempt.<ordinal>`. It is
/// a record that a crash exercise alone writes, so it is one of the kinds over which the reading exercise's
/// check gives no verdict ([`instants::crashless`]).
const ATTEMPT: &str = "reuse-attempt";
/// The period at which a command reads the state directory for the owner's record.
pub(super) const WATCH: Duration = Duration::from_millis(10);
/// The least time between two asks of a command that asks again: a `fill` that waits for every acknowledged act
/// to be owed, and `settle` in the form `settled`, which waits for a record with no command outstanding. A
/// change of the value moves both periods.
pub(super) const ASK_AGAIN: Duration = Duration::from_millis(100);
/// `reuse` reserves 8 state-directory entries: its record, its asks, the settle record that the pass of a first
/// tenure in the form `killed` writes, and a staging name for each.
const REUSE_RESERVE: usize = 8;
/// The cell's refusal of a stop mark that holds this boot's id, as [`marked`] returns it. The standing release
/// hands that text on behind its own word, and `kill` takes a release as refused under this boot's mark by it.
pub(super) const UNPROVEN_STOP: &str =
    "a driver's stop was unproven in this boot: reboot the host before the next bind";
/// The diagnostic of the bound node as the standing settlement joins it behind a release's refusal, with its
/// separator: the volume's block node did not return inside the release's limit. The settlement of `kill`
/// joins no other text behind the mark's refusal, and a case holds the constant to what it returns.
pub(super) const NODE_LATE: &str = "; the volume's block node did not return inside the limit";
/// The cell's answer for a state directory that holds no identity record, as the reader of that record returns
/// it: `kill` tells such a directory from one whose identity record stands and does not read.
pub(super) const NO_IDENTITY: &str = "the state directory holds no identity record";

thread_local! {
    /// `MARKED` runs in [`kill_run`] between its two reads of the stop mark through [`marked`]. It holds
    /// nothing unless a case installed a hook on the calling thread.
    pub(super) static MARKED: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

pub(super) fn failed(why: &str) -> i32 {
    told(format_args!("{why}"));
    1
}

/// The deadline of one wait: `limit_s` seconds behind the clock's reading at the call.
pub(super) fn window(clock: &mut dyn FnMut() -> Option<u64>, limit_s: u64) -> Result<u64, String> {
    let end = clock().and_then(|now| now.checked_add(limit_s.checked_mul(1_000_000)?));
    end.ok_or_else(|| "the clock".to_owned())
}

/// The request of `op` on `key` at `version`, in the class the pattern gives the key.
fn asked(pattern: &Pattern, op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: pattern.class(key),
    }
}

/// The keys whose last ledger row is a fill, each with that row's version, in the order of those rows.
pub(crate) fn filled(ledger: &Ledger) -> Vec<(u64, u64)> {
    let rows = || (0..).zip(&ledger.lines);
    let last: BTreeMap<u64, usize> = rows().map(|(at, line)| (line.key, at)).collect();
    let fills = rows().filter(|(at, line)| line.op == Op::Fill && last.get(&line.key) == Some(at));
    fills.map(|(_, line)| (line.key, line.version)).collect()
}

/// The keys that [`filled`] reads from `ledger`, as a set: the keys that one pass of `reuse` over that ledger
/// reads. A refill appends a fill of a filled key, so the set is the same ahead of a pass and behind it.
fn domain(ledger: &Ledger) -> BTreeSet<u64> {
    filled(ledger).into_iter().map(|(key, _)| key).collect()
}

/// The rows of `ledger` that one pass of `reuse` could read where the ledger held `began` rows as the pass
/// began, the record's first count: those first rows. A row behind them is one that the pass itself or a
/// later command appended, so no read of the pass saw the ledger with it.
fn ahead(ledger: &Ledger, began: u64) -> Ledger {
    let mut read = ledger.clone();
    read.lines
        .truncate(usize::try_from(began).unwrap_or(usize::MAX));
    read
}

/// The keys that one pass of `reuse` could read from `ledger` where its first count is `began`: the keys that
/// [`domain`] reads from the rows of [`ahead`]. A key that a later row first filled is no key of such a pass,
/// and a key that a later row invalidated is one. With a first count of 0 no key is one that the pass could
/// read.
fn domain_ahead(ledger: &Ledger, began: u64) -> BTreeSet<u64> {
    domain(&ahead(ledger, began))
}

/// `sessioned` requires the owner's reply to stand under `session`, the session of the open record.
pub(super) fn sessioned(reply: &Reply, session: u64) -> Result<(), String> {
    match reply.session == session {
        true => Ok(()),
        false => Err(format!(
            "the owner answers under session {}, and the open record names session {session}",
            reply.session
        )),
    }
}

/// The state directory, the cycle's base and the ordinal of the start a command serves.
pub(super) type At<'a> = (&'a Path, &'a Base, u64);

/// A command's clock and its pause: the wait between two refills of its stream and between two reads or two
/// asks for the owner's record. The watcher of a fill and the fill's wait for that watcher's relay take neither:
/// the watcher runs on a thread of its own, which the command's clock and pause do not cross. The two sleep on the
/// host's clock and read one [`Shared`] clock for the limit of that wait. `reuse` takes a clock and no pause: its
/// limits are read from that clock, and its wait between two reads for the answer to an ask sleeps on the host's
/// clock.
pub(crate) type Timing<'t> = (
    &'t mut dyn FnMut() -> Option<u64>,
    &'t mut dyn FnMut(Duration),
);

/// The clock of a fill's wait for its relay, which the fill's thread and its watcher's both read.
pub(super) type Shared<'t> = &'t (dyn Fn() -> Option<u64> + Sync);

/// The watcher's look at whether the fill's owner has ended, as the fill's connection gives it
/// ([`Call::ending`]), and the look's words where it failed. It is `Ok(false)` where the fill installed no look:
/// ahead of its connection, behind its end and under [`Lines::Both`]. Under [`Lines::Instant`] a connection that
/// hands out no look gets one that fails.
pub(super) type Look<'t> = &'t (dyn Fn() -> Result<bool, String> + Sync);

/// The look that a fill's connection handed out ([`Call::ending`]), as the fill keeps it for its watcher.
type OwnLook = Box<dyn Fn() -> Result<bool, String> + Send>;

/// What the pass of a first tenure in the form `killed` takes its owner's record with: the start it asks, the
/// clock that its limits are read from, the stream of its two lines, and the place of the record, which holds
/// none until the pass takes one.
type Asking<'t> = (
    At<'t>,
    &'t mut dyn FnMut() -> Option<u64>,
    &'t mut dyn Write,
    &'t mut Option<Record>,
);

/// `answer` publishes an ask for the owner of the start `at` names and waits for the record that states it, one
/// `pause` of `WATCH` between two reads. It reads the clock behind each read of the record, and takes a record
/// only where that reading lies inside the limit: an answer first read behind the limit is refused as one that
/// never came is.
///
/// # Errors
///
/// `answer` returns [`instants::ask`]'s error, the refusal of the owner's record, and an error where no record
/// that states the ask is read ahead of `limit_us`.
/// `answer` returns an error that names both sessions when a record states the ask under a session other than
/// `session`, the session of the start's open record.
pub(super) fn answer(
    at: At<'_>,
    session: u64,
    (clock, limit_us): Clock<'_>,
    pause: &mut dyn FnMut(Duration),
) -> Result<Record, String> {
    let (dir, base, ordinal) = at;
    let number = instants::ask(dir, base, ordinal)?;
    answered(at, (number, session), (clock, limit_us), pause)
}

/// `answered` is the wait of [`answer`] for an ask that stands: it reads for the record of the start `at` names
/// that states ask `number`, one `pause` of `WATCH` between two reads, and publishes nothing. It holds the
/// record to `session` and its reading of the clock to the limit as [`answer`] states both, so a command that
/// publishes its ask itself, ahead of an act it sends, waits for the answer by the same rules.
///
/// # Errors
///
/// `answered` returns the refusal of the owner's record, an error where no record that states `number` is read
/// ahead of `limit_us`, and an error that names both sessions where a record states `number` under another
/// session than `session`.
fn answered(
    (dir, base, ordinal): At<'_>,
    (number, session): (u64, u64),
    (clock, limit_us): Clock<'_>,
    pause: &mut dyn FnMut(Duration),
) -> Result<Record, String> {
    loop {
        let record = Record::read(dir, base, ordinal)?;
        let ahead = inside(clock(), limit_us);
        match record {
            Some(record) if record.ask == Some(number) && record.session != session => {
                return Err(format!(
                    "the record of start {ordinal} answers ask {number} under session {}, and the open record \
                     names session {session}",
                    record.session
                ));
            }
            Some(record) if ahead && record.ask == Some(number) => return Ok(record),
            _ if !ahead => {
                return Err(format!(
                    "the owner of start {ordinal} stated no record for ask {number} inside the limit"
                ));
            }
            _ => pause(WATCH),
        }
    }
}

/// What a fill's word reads once it is no longer open.
pub(super) enum Word {
    /// The watcher took the word ahead of its first line: a call's error that finds it taken can be the cut.
    Taken,
    /// A call ended in an error or in a reply that is no acknowledgment, or the fill ended: the watcher prints no
    /// line.
    Closed,
}

/// The lines a fill's watcher writes for the record it relays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lines {
    /// `HELD` with the record's line and then `INSTANT` with the instant's word: the crash exercise's fill.
    Both,
    /// `INSTANT` with the state's word alone, in the form of the fixture owner's line: the cell's fill behind
    /// a gated owner's hold at a state of a fill.
    Instant,
}

/// What the connection of a `fill` notes for its command: the connection itself, kept for the stream behind the
/// standing fill, with the pattern and the session it was made under; the count of the owner's acknowledgments;
/// and the first call error, paired with whether that call ran its hook. [`Relay`] raises `sent` where the
/// connection runs the hook of a call. The cell's connection runs it behind a request that it wrote whole and
/// ahead of the wait for that request's reply, so there `sent` says that the first request of an act was written.
/// `word` is set once: the fill's watcher takes it ahead of its first write of a line, [`Relay`] closes it where
/// a call ends in an error or in a reply that is no acknowledgment under the session, and [`Ended`] closes it
/// where the fill ends. The fill raises `lost` on the watcher's thread where the watcher ended with an error,
/// behind which no relay can follow.
pub(super) struct Noted<C> {
    call: RefCell<Option<C>>,
    under: RefCell<Option<(Pattern, Option<u64>)>>,
    acked: Cell<u64>,
    sent: AtomicBool,
    pub(super) word: OnceLock<Word>,
    pub(super) lost: AtomicBool,
    failed: RefCell<Option<(String, bool)>>,
}

impl<C> Noted<C> {
    /// A connected fill starts with zero acknowledged acts: `call` stands for `pattern` under `session`.
    pub(super) fn connected(call: C, pattern: Pattern, session: u64) -> Self {
        Self {
            call: RefCell::new(Some(call)),
            under: RefCell::new(Some((pattern, Some(session)))),
            acked: Cell::new(0),
            sent: AtomicBool::new(false),
            word: OnceLock::new(),
            lost: AtomicBool::new(false),
            failed: RefCell::new(None),
        }
    }

    /// The session of the open record that the fill connected under.
    fn session(&self) -> Result<u64, String> {
        let under = self.under.borrow();
        let (_, session) = under.as_ref().ok_or("the fill connected to no owner")?;
        session.ok_or_else(|| "the open record names no session".to_owned())
    }
}

/// `Relay` is the `Call` the standing fill sends through. Beside `streaming` it publishes the fill's one ask
/// behind the acknowledgment that `ask` counts, and stores the ask's number where the watcher reads it.
/// It counts an acknowledgment, and publishes that ask, only under the session the fill connected under: the
/// standing fill refuses a reply of another session behind the call, so such a reply is no act of the fill's
/// midpoint, and the fill then publishes no ask and relays no record for it.
///
/// The fill's stream sends refills through `Relay`. `Relay` calls the connection through [`Call::called`] and
/// raises [`Noted::sent`] in the hook, so over the cell's connection the flag stands while the first act's request
/// awaits its reply and stays down where the channel ended ahead of that request. A call that ends in an error
/// closes [`Noted::word`] where it is open, and `Relay` records the first such error with whether the hook ran.
/// An error that the channel held ahead of the watcher's take, and that `Relay` reads behind it, finds the word
/// taken. A reply that is no acknowledgment under the session closes the word as well, since the standing fill and
/// the stream each end at it, and `Relay` records no error for it: such a reply is no cut.
///
/// For a fill whose line times a power cut, `Relay` also bounds the watcher while a call is outstanding
/// ([`Relay::bounding`]). Ahead of each request it takes the limit's lock, which waits until [`watched`] ends its
/// turn, reads the fill's clock under it, writes the end of that call, that reading and the limit's seconds behind
/// it, into the watcher's limit, and frees the lock ahead of the request. The channel arms its own limit behind
/// that reading, so the end is no later than the channel's. Behind the reply it takes that end back only while the
/// word is open. A call that closed the word, or found it taken, returns with no wait for the watcher's turn: the
/// end that stays binds no one, since no later turn of the watcher takes the word.
pub(super) struct Relay<'n, C> {
    noted: &'n Noted<C>,
    ask: Option<(At<'n>, u64, &'n AtomicU64)>,
    claim: Option<(&'n Path, String, String)>,
    /// The watcher's limit, the fill's clock and the limit's seconds, where the relay bounds the watcher by the
    /// end of each call: under [`Lines::Instant`] alone.
    ends: Option<(&'n Mutex<Option<u64>>, Shared<'n>, u64)>,
    /// The status the owner's refusal of the last call stated, as [`Call::refused_as`] gives it: `None` ahead of
    /// the first call and behind every reply that is no such refusal.
    refused: Option<String>,
}

impl<'n, C> Relay<'n, C> {
    /// The relay over the connection of `noted` with no ask and no claim: the stream's behind the standing fill.
    pub(super) fn over(noted: &'n Noted<C>) -> Self {
        Self {
            noted,
            ask: None,
            claim: None,
            ends: None,
            refused: None,
        }
    }

    /// The relay of a fill whose line times a power cut: [`Relay::over`] that also bounds the watcher by the end
    /// of each call. `ends` is the watcher's limit, the fill's clock and the limit's seconds.
    pub(super) fn bounding(
        noted: &'n Noted<C>,
        ends: (&'n Mutex<Option<u64>>, Shared<'n>, u64),
    ) -> Self {
        Self {
            ends: Some(ends),
            ..Self::over(noted)
        }
    }
}

impl<C: Call> Call for Relay<'_, C> {
    fn refused_as(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.refused = None;
        let noted = self.noted;
        let mut held = noted.call.borrow_mut();
        let call = held.as_mut().ok_or("the fill holds no connection")?;
        if let Some((dir, name, line)) = &self.claim {
            state::lodged_first(dir, name, line.as_bytes())
                .map_err(|error| format!("{name}: {:?}", error.kind()))?;
            self.claim = None;
        }
        let mut written = false;
        if let Some((limit, now, limit_s)) = self.ends {
            let mut limit = limit.lock().unwrap_or_else(PoisonError::into_inner);
            *limit = Some(window(&mut || now(), limit_s).unwrap_or(0));
        }
        let reply = call.called(request, &mut || {
            written = true;
            noted.sent.store(true, Ordering::Release);
        });
        self.refused = call.refused_as().map(str::to_owned);
        let connected = noted.session().ok();
        match &reply {
            Ok(reply) if reply.replied == Replied::Acked && connected == Some(reply.session) => {
                noted.acked.set(noted.acked.get() + 1);
                if let Some(((dir, base, ordinal), after, asked)) = self.ask
                    && noted.acked.get() == after
                {
                    match instants::ask(dir, base, ordinal) {
                        Ok(number) => asked.store(number, Ordering::Release),
                        Err(why) => told(format_args!("{why}")),
                    }
                }
            }
            Ok(_) => {
                let _ = noted.word.set(Word::Closed);
            }
            Err(why) => {
                let _ = noted.word.set(Word::Closed);
                let mut failed = noted.failed.borrow_mut();
                failed.get_or_insert_with(|| (why.clone(), written));
            }
        }
        if let Some((limit, ..)) = self.ends
            && noted.word.get().is_none()
        {
            *limit.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
        reply
    }
}

/// `Written` is the connection of one pass of `reuse` with one note: whether the connection wrote a request
/// of the pass whole. It sends each call through [`Call::called`], whose hook the cell's connection runs once
/// behind a request that it wrote whole and ahead of that request's reply, and not at all for a call that
/// ended ahead of its request or inside its write. A connection that does not tell the two apart runs the
/// hook ahead of each call, so its pass reads as one that wrote.
struct Written<C> {
    call: C,
    whole: bool,
}

impl<C: Call> Call for Written<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let whole = &mut self.whole;
        self.call.called(request, &mut || *whole = true)
    }
}

/// Whether `error` is the cell's channel's report of a channel that ended or broke, which is what a kill of
/// the owner leaves of a call and what another end of the owner leaves as well. The texts are those of
/// `cell/channel.rs`: of `Remote::sent` and `Remote::unchecked` for a channel that ended, and of `broken` for
/// one that broke.
fn channel_ended(error: &str) -> bool {
    error == "the channel ended" || error.starts_with("the channel: ")
}

/// Whether `error` is the cell's channel's report of a call that ended with no reply or at its limit: a
/// channel that ended or broke, as [`channel_ended`] reads it, and the text of `left` in `cell/channel.rs`
/// for a passed limit. `unanswered` takes no other error of a call as such a
/// report: one that names a reply or a clock, among others, or a failure of the channel ahead of the call, whose
/// cause the call's error does not state.
fn unanswered(error: &str) -> bool {
    channel_ended(error) || error == "the owner did not answer inside the limit"
}

/// `InTurn` is one output that the fill and its watcher share: each writes a whole line under the lock and holds it
/// for that line alone.
/// A write that finds the lock poisoned by a panic returns an I/O error ([`InTurn::turn`]).
struct InTurn<'o, W>(&'o Mutex<W>);

impl<W> InTurn<'_, W> {
    /// `turn` returns an I/O error on mutex poisoning because a panic may have interrupted an output line.
    fn turn(&self) -> std::io::Result<std::sync::MutexGuard<'_, W>> {
        let torn = |_| std::io::Error::other("a panic left the fill's output inside a line");
        self.0.lock().map_err(torn)
    }
}

impl<W: Write> Write for InTurn<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.turn()?.write(bytes)
    }

    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.turn()?.write_all(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.turn()?.flush()
    }
}

/// `Ended` ends the watcher of a fill at its drop, also where the fill's scope unwinds: it closes the fill's word
/// where that is open and then raises its flag, so the watcher's last read relays nothing.
struct Ended<'f>(&'f AtomicBool, &'f OnceLock<Word>);

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        let _ = self.1.set(Word::Closed);
        self.0.store(true, Ordering::Release);
    }
}

/// `watched` reads for the owner's record of `instant` until it stands or `done` is raised, and relays it: `HELD`
/// with the record, then `INSTANT` with the instant's word on a line of its own, or under [`Lines::Instant`] that
/// second line alone. A held instant's record names that
/// word; the record beside `streaming` answers the fill's one ask, whose number `asked` holds once it is published.
/// `watched` relays a matching record only when `session` is `Some(record.session)`. For a point it reads the
/// standing trip record in the place of the owner's record, which [`super::point::held`] holds to the fill's start
/// and that point, and `limit` and `word` bind the relay of its line as they bind the owner's record's. Under
/// [`Lines::Instant`], whose line times a power cut, it takes that record through [`super::point::synced`], ahead of
/// reading `now`.
///
/// `watched` requires `sent` before reading a record, and takes `word`, the fill's [`Noted::word`], before writing
/// either line. It takes `word` for a matching record alone. Once `limit` holds the end of the fill's wait for the
/// relay, a reading of the clock `now`, it reads `now` behind each matching record and relays none that it read at
/// or behind the limit; a clock that gives no reading reads as behind it. It looks at the limit and takes the word
/// under the lock of `limit`, which the fill holds from its reading of the wait's start until the limit stands: a
/// record that finds no limit there was read ahead of that wait. Under [`Lines::Both`] it reads the record first
/// and takes that lock behind a matching record, so its read never keeps the fill's last wait from starting.
/// Under [`Lines::Instant`] the fill's [`Relay`]
/// also writes the end of each call it is about to make into `limit`, so the watcher relays no record that it
/// first read at or behind the end of the call that is outstanding. There `watched` takes the lock ahead of its
/// read of the record and holds it through `word.set(Word::Taken)`: it checks each record against the `limit` in
/// effect when it reads the record, and that end governs whether `watched` can take the record, even if the
/// call's acknowledgment follows the read. A turn that finds no record frees the lock ahead of its sleep. The
/// fill's last wait takes the lock behind a turn that is in flight, so its limit counts from that turn's end, and
/// a record that the turn read finds no limit and is relayed.
///
/// Behind a record inside the limit and ahead of its take of the word it asks `ended` once, and relays no record
/// beside an owner whose connection reads as ended: the line then says that the owner had not ended at that look,
/// and nothing of the owner behind it. A look that fails is no knowledge that the owner stands: the watcher
/// returns it as its error, with no line written and the word left open.
/// Beside a held instant it refuses a matching record that counts fewer acknowledged acts than a watch over `keys`
/// keys is armed behind, as [`halfway`] reads it, and beside `streaming` a matching record that names a range or
/// counts fewer acts than the fill asked behind. It refuses a matching record of either that states another act in
/// flight than [`flown`] admits. No owner writes one of these. It refuses such a record ahead of its look at the
/// limit and of its take of the word.
/// It returns `Ok(false)` with no line written when `done` is raised while `sent` is unset: the fill wrote no
/// request of an act whole, whatever record stands for its start. It returns `Ok(false)` with no line written as
/// well where it read a matching record behind the limit, and where that record finds `word` closed: by a call
/// that ended with no acknowledgment, or by the fill's end.
///
/// # Errors
///
/// `watched` returns the refusal of the owner's record, the failure of the look at the owner's end and the failure
/// of a line's write.
pub(super) fn watched(
    (dir, base, ordinal): At<'_>,
    (instant, session, keys): (Instant, Option<u64>, u64),
    (asked, sent): (&AtomicU64, &AtomicBool),
    (done, word): (&AtomicBool, &OnceLock<Word>),
    (limit, now, ended): (&Mutex<Option<u64>>, Shared<'_>, Look<'_>),
    (lines, out): (Lines, &mut impl Write),
) -> Result<bool, String> {
    loop {
        let last = done.load(Ordering::Acquire);
        let early = (lines == Lines::Instant).then(|| limit.lock().unwrap());
        let fits = |record: &Record| {
            let number = asked.load(Ordering::Acquire);
            let named = match instant.held() {
                true => record.instant == instant.word(),
                false => number != 0 && record.ask == Some(number),
            };
            named && Some(record.session) == session
        };
        let read = match (sent.load(Ordering::Acquire), instant.point()) {
            (false, _) => None,
            (true, None) => match Record::read(dir, base, ordinal)?.filter(fits) {
                None => None,
                Some(record) => {
                    flown(&record, ordinal)?;
                    if instant.held() {
                        halfway(&record, ordinal, keys)?;
                    } else if !record.ranges.is_empty() || record.acked < asks_behind(keys) {
                        return Err(format!(
                            "{} answers the fill's ask with {} ranges behind {} acknowledged acts, and an owner \
                             beside {} answers it with none, behind {} or more",
                            record_name("instant", ordinal),
                            record.ranges.len(),
                            record.acked,
                            instant.word(),
                            asks_behind(keys)
                        ));
                    }
                    Some(instants::line(&record))
                }
            },
            (true, Some(point)) => match lines {
                Lines::Both => super::point::held(dir, (base, ordinal), point)?,
                Lines::Instant => super::point::synced(dir, (base, ordinal), point)?,
            },
        };
        if let Some(record) = read {
            let limit = early.unwrap_or_else(|| limit.lock().unwrap());
            if limit.is_some_and(|end| !inside(now(), end)) {
                return Ok(false);
            }
            let gone =
                ended().map_err(|why| format!("the fill's look at its owner's end: {why}"))?;
            if gone || word.set(Word::Taken).is_err() {
                return Ok(false);
            }
            drop(limit);
            let held = match lines {
                Lines::Both => tagged(out, "HELD", record.trim_end()),
                Lines::Instant => Ok(()),
            };
            let written = held.and_then(|()| tagged(out, "INSTANT", instant.word()));
            return match written {
                Ok(()) => Ok(true),
                Err(error) => Err(format!("standard output: {:?}", error.kind())),
            };
        }
        drop(early);
        if last {
            return Ok(false);
        }
        std::thread::sleep(WATCH);
    }
}

/// `halfway` holds `record`, the owner's record of start `ordinal`, to the count of acknowledged acts at which a
/// watch over `keys` keys is armed, half of them, as [`instants::Watch::armed`] reads it: a hold's record and a
/// record that names a range are each written by an armed watch alone, on a turn that counts no fewer acknowledged
/// acts than the turn that armed it.
///
/// # Errors
///
/// `halfway` returns an error where `record` counts fewer acknowledged acts than half of `keys`.
fn halfway(record: &Record, ordinal: u64, keys: u64) -> Result<(), String> {
    if record.acked >= keys / 2 {
        return Ok(());
    }
    Err(format!(
        "{} states a hold or names a range behind {} acknowledged acts, and a watch over {keys} keys is armed \
         behind {}",
        record_name("instant", ordinal),
        record.acked,
        keys / 2
    ))
}

/// `flown` admits `record`, the owner's record of start `ordinal`, where it states no act in flight, a fill or an
/// invalidation: the owner's wire counts those two in flight and no other act.
///
/// # Errors
///
/// `flown` returns an error for a record with another act in flight, which names the record and none of its text.
fn flown(record: &Record, ordinal: u64) -> Result<(), String> {
    let counted = [Op::Fill.word(), Op::Invalidate.word()];
    match &record.in_flight {
        Some(flight) if !counted.contains(&flight.op.as_str()) => Err(format!(
            "{} states an act in flight that is neither a fill nor an invalidation, and an owner's record states \
             one of those two alone",
            record_name("instant", ordinal)
        )),
        _ => Ok(()),
    }
}

/// The count of acknowledged acts behind which a streaming fill of `keys` keys asks for the owner's record. The
/// owner counts an act ahead of its acknowledgment's reply, so its answer to that ask counts as many or more.
fn asks_behind(keys: u64) -> u64 {
    (keys / 2).max(1)
}

/// `refill` sends the fill of `key` at `version` and returns the owner's answer. Behind an acknowledgment it
/// appends the fill's ledger row; an answer that is no acknowledgment takes no row.
///
/// # Errors
///
/// `refill` returns the ledger's refusal of the row, the channel's error, and an error for an answer under
/// another session than `session`, whatever the answer reads.
fn refill(
    call: &mut dyn Call,
    book: &mut Book,
    pattern: &Pattern,
    (key, version): (u64, u64),
    session: u64,
) -> Result<Replied, String> {
    book.room(Op::Fill, key, version, session)?;
    let reply = call.call(asked(pattern, Op::Fill, key, version))?;
    sessioned(&reply, session)?;
    if reply.replied == Replied::Acked {
        book.append(Op::Fill, key, version, session)?;
    }
    Ok(reply.replied)
}

/// The error of a refill of `key` that the owner answered with `replied`, which is no acknowledgment.
fn unacked_refill(key: u64, replied: &Replied) -> String {
    format!("the owner answered {replied:?} to the refill of key {key}")
}

/// `streamed` refills, behind the pattern's last act, each key that [`filled`] reads from the ledger, at its row's
/// version: `given.rounds` rounds with one `pause` of `given.pace_ms` between two refills and none behind the
/// last, until a call ends with no reply. It holds the ledger from its first refill to its return, so it sleeps
/// no pace with the ledger held behind a stream it sent whole. It samples [`Noted::lost`] ahead of the ledger,
/// ahead of each pause and ahead of each refill, behind that refill's pause, and begins no pause and no refill
/// behind a read that finds the flag raised: behind a watcher that ended with an error no relay follows, so
/// the stream's further refills would serve no instant, and a pace slept with the ledger held would serve none
/// either. The flag is sampled and not held: a refill whose read came ahead of the watcher's error is sent,
/// and keeps its row behind the owner's acknowledgment.
///
/// # Errors
///
/// Before the first refill, `streamed` checks that the reopened ledger contains exactly the pattern's acts in
/// order, each under the connected session. `streamed` returns an error on a mismatch, an error where a read
/// of [`Noted::lost`] finds the watcher's relay lost, and propagates errors from [`refill`].
pub(super) fn streamed<C: Call>(
    exercise: &Exercise,
    given: &Given,
    noted: &Noted<C>,
    pause: &mut dyn FnMut(Duration),
) -> Result<(), String> {
    let under = noted.under.borrow();
    let (pattern, _) = under.as_ref().ok_or("the fill connected to no owner")?;
    let session = noted.session()?;
    let relay = || match noted.lost.load(Ordering::Acquire) {
        true => Err(
            "the relay of the owner's record failed: the stream sends no further refill".to_owned(),
        ),
        false => Ok(()),
    };
    relay()?;
    let dir = exercise.base.state.as_path();
    let (ledger, mut book) =
        Book::open(dir, &exercise.header())?.ok_or("the ledger left its name behind the fill")?;
    let acts = pattern.steps().count();
    let whole = unwritten(pattern, &ledger).is_none()
        && ledger.lines.len() == acts
        && ledger.lines.iter().all(|line| line.session == session);
    if !whole {
        return Err(format!(
            "the ledger's rows are not the pattern's {acts} acts, each once in order under session {session}"
        ));
    }
    let (keys, mut call) = (filled(&ledger), Relay::over(noted));
    if keys.is_empty() {
        return Ok(());
    }
    let pace = Duration::from_millis(given.pace_ms);
    let mut sent = false;
    for _ in 0..given.rounds {
        for row in &keys {
            if std::mem::replace(&mut sent, true) {
                relay()?;
                pause(pace);
            }
            relay()?;
            match refill(&mut call, &mut book, pattern, *row, session)? {
                Replied::Acked => {}
                replied => return Err(unacked_refill(row.0, &replied)),
            }
        }
    }
    Ok(())
}

/// `settled` asks for the owner's record, at most once in `ASK_AGAIN`, until it counts each of the `acked` acts
/// as owed. It waits by its `pause` alone: one of `ASK_AGAIN` between two asks, beside those of [`answer`].
/// Where less than `ASK_AGAIN` is left to the limit it waits that time and asks no more: the wait then ends at
/// the limit, and `settled` returns the error of the count that stands.
/// `settled` retries only if the clock still reads below `limit_us` after its pause.
pub(super) fn settled(
    at: At<'_>,
    (acked, session): (u64, u64),
    (clock, pause): Timing<'_>,
) -> Result<(), String> {
    let limit_us = window(clock, at.1.limit_s)?;
    loop {
        let record = answer(at, session, (&mut *clock, limit_us), &mut *pause)?;
        if (record.acked, record.owed) == (acked, acked) {
            return Ok(());
        }
        let left = clock().and_then(|now| limit_us.checked_sub(now));
        let mut ahead = left.is_some_and(|left| left > 0);
        if let Some(left) = left.filter(|_| ahead) {
            pause(ASK_AGAIN.min(Duration::from_micros(left)));
            ahead = inside(clock(), limit_us);
        }
        if !ahead {
            return Err(format!(
                "the owner's record counts {} of {acked} acknowledged acts as owed at the limit",
                record.owed
            ));
        }
    }
}

pub(crate) enum StateDir {
    /// The command opens the exercise's state path once and requires this user as the directory's owner.
    Of(u32),
    /// The command uses the caller's open directory descriptor.
    Held(std::fs::File),
}

impl From<u32> for StateDir {
    fn from(owner: u32) -> Self {
        Self::Of(owner)
    }
}

impl StateDir {
    /// For `Of`, [`outside_state`] checks `inputs` against `dir` before [`commands::state_held`] opens the
    /// directory. For `Held`, [`outside_state`] checks `inputs` against the caller's directory, which `held`
    /// returns for any `dir`.
    fn held(self, dir: &Path, inputs: &[(&str, &Path)]) -> Result<std::fs::File, String> {
        match self {
            Self::Of(owner) => {
                outside_state(dir, inputs).and_then(|()| commands::state_held(dir, owner))
            }
            Self::Held(held) => outside_state(&commands::pinned(&held), inputs).map(|()| held),
        }
    }
}

pub(crate) fn fill_command(var: Var<'_>) -> i32 {
    if let Err(why) = Form::read(var) {
        return usage(&why);
    }
    let caller = (0, (own_euid(), &Host::system()));
    match stated_as(var, caller) {
        Ok(exercise) => fill_in(var, exercise, StateDir::Of(0)),
        Err(why) => usage(&why),
    }
}

pub(crate) fn fill_in(var: Var<'_>, exercise: Exercise, state: StateDir) -> i32 {
    match Given::read(var).and_then(|given| given.leaving(var)) {
        Ok(given) => {
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let out = &mut Printed;
            filling(&exercise, state, &given, commands::remote, timing, out)
        }
        Err(why) => usage(&why),
    }
}

/// `stopping_short` sends the pattern as the standing fill does, up to the fill of its last key, and leaves that fill and
/// every act behind it unsent. The pattern that a fill sends is one round, also behind a former owner's or a
/// generation change's rows, so the first fill of that key is the round's.
///
/// # Errors
///
/// As the standing fill: the failure of an act, and of the line `FILLED`, which counts the acts sent.
fn stopping_short(
    call: &mut dyn Call,
    book: &mut Book,
    session: u64,
    pattern: &Pattern,
) -> Result<(), String> {
    let mut sent = 0_u64;
    for act in pattern.steps() {
        if (act.op, act.key + 1) == (Op::Fill, pattern.keys) {
            break;
        }
        acted(call, book, session, pattern, act)?;
        sent += 1;
    }
    let line = json!({"acts": sent, "session": session}).to_string();
    tagged(&mut Printed, "FILLED", &line).map_err(|error| {
        let sent = "the acts that the fill sent stand in the ledger";
        format!("standard output: {:?}; {sent}", error.kind())
    })
}

/// `filling` sends the cycle's pattern through the standing fill and goes on as `given`'s instant says, under
/// its own hold of the state directory, which `owner` owns: it reads the cycle's records, asks, watches, settles
/// and streams in the directory that hold pins, whatever the configured path names later.
///
/// At a held instant a watcher relays the owner's record while the act in flight waits for its reply; the fill
/// sends nothing more, and its wait ends with the channel or at the limit. Beside `streaming` the fill asks for
/// the record behind the acknowledgment of half of the first fills, relays it once it stands and streams behind
/// the pattern's last act. With no instant it waits until the owner's record counts every acknowledged act as
/// owed. It does the same beside an instant of the pass, which it relays none of: the pass starts behind the fill,
/// on another command's order. Where `given` leaves the pattern's end, it sends the acts that [`stopping_short`] does and
/// waits for those. The watcher and the settlement take a record only under the session of the last start's open
/// record.
/// Behind a pattern or a stream that it sent whole, a fill at a held instant or behind its published ask waits
/// for the relay to its limit; a streaming fill whose ask could not be published waits for no relay and sends
/// no stream, and a stream begins no refill and no pause behind a read that finds the watcher ended with an
/// error, while a refill whose read came ahead of that error is sent and keeps its row.
///
/// It exits 2 for a state directory it cannot hold, where the standing fill exits 2, where the start history,
/// the last start's armed record or its open record is refused, where `given` is not what the last start was
/// armed with, and where `given` holds a held instant and the last start stands behind an earlier start of the
/// cycle, which arms no hold. Beside an instant of the pass it exits as with none. With another instant it exits 0
/// where the instant was relayed and the fill sent every
/// act or was cut at the instant: its call ended with no reply or at its limit, as [`unanswered`] reads the
/// call's error, and that error found [`Noted::word`] taken by the watcher. A kill on the flushed `INSTANT` line
/// is such a cut wherever the watcher stands behind its flush, and so is an error that the channel held ahead of
/// the take and that [`Relay`] read behind it. Where the call that the cut ended wrote no request whole, it lost
/// no reply, and `filling` states that cut in one line of the error stream. It exits 1
/// otherwise: also behind a relayed instant for another error of a call, such as a reply under another session
/// or a clock that cannot be read, and where the owner's record is refused, as a record that no owner beside the
/// fill's instant writes is, or stands under another session, the streaming ask could not be published, the relay's
/// line cannot be written or the watcher ended in a panic.
/// A word that is closed ahead of the watcher's take keeps both lines out, whatever record the watcher sees
/// afterwards, and decides no exit. The fill exits 1 behind a call's error, behind an act that failed though its
/// call returned a reply, such as a refused act or an acknowledged one whose row cannot be written, and where its
/// wait for the relay reached its limit. It exits 2 behind a refusal of the standing fill, which closes the word
/// as every end of the fill does. The error stream's line of the standing fill's failure stands behind the close,
/// so no watcher takes the word behind a failure that `filling` has told. Once the wait for the relay begins, its
/// limit decides as well whether a record that the watcher has read is relayed. It bounds neither that read nor a
/// write of the two lines: a standard output that takes no byte holds the fill at its join of the watcher.
/// It exits 1 as well where the system gives the watcher no thread: the fill then ends ahead of the standing
/// fill, connects to no owner and sends no act of the pattern.
/// The call's error is told on the error stream in the channel's own words, so a reader of the fill's output
/// tells a call that ended with no reply from one that ended at its limit. The two lines of standard output
/// alone are ordered, `HELD` and then `INSTANT`: the error stream's line can stand ahead of them, where the call's
/// error finds the word taken and the two lines unwritten.
/// A fill that wrote no request of an act whole prints neither line: one that is refused ahead of its connection,
/// and one whose connection ends ahead of the pattern's first request. This, and the cut that wrote no request,
/// rest on a connection that runs the hook of [`Call::called`] behind the whole write alone, as the cell's does,
/// which the command `fill` takes; one with the provided body runs it as the call begins.
/// With none it exits as the standing fill, and 1 at once where the clock cannot be read, where an ask cannot be
/// published and where the owner's record is refused or answers the ask under another session, and 1 at its
/// limit where no record answers the ask inside it or the acts are not owed.
/// Behind a start that was armed with `late` the owner holds at nothing and relays nothing, so the fill starts
/// no watcher and exits as one with no instant. Its `given` still states `late`, as the armed record does; the
/// fill reads no timeout, which the `start` and its owner alone take.
pub(crate) fn filling<C: Call>(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    given: &Given,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut (impl Write + Send),
) -> i32 {
    filling_with(
        exercise,
        state,
        given,
        connect,
        (clock, pause),
        out,
        (&clock_us, |scope, watcher| {
            std::thread::Builder::new().spawn_scoped(scope, watcher)
        }),
    )
}

fn worded(given: &Given, armed: Option<&Armed>) -> String {
    let pointed = |instant: Instant| instant.point().is_some();
    let armed = armed.map(|armed| armed.instant);
    match given.instant.is_some_and(pointed) || armed.is_some_and(pointed) {
        true => Reader::name(instants::POINT),
        false => Reader::name(instants::INSTANT),
    }
}

pub(super) fn unarmed_behind(given: &Given, armed: Option<&Armed>, last: u64) -> String {
    let name = worded(given, armed);
    format!("{name}: start {last} stands behind an earlier start of the cycle and arms no hold")
}

pub(super) fn armed_as(given: &Given, armed: Option<&Armed>) -> Result<(), String> {
    let same = match armed {
        None => given.instant.is_none(),
        Some(armed) => armed.holds(given),
    };
    if same {
        return Ok(());
    }
    let name = worded(given, armed);
    let other = match name == Reader::name(instants::POINT) {
        true => "another point, with an instant or with none",
        false => "another instant or stream, or with none",
    };
    Err(format!("{name}: the last start was armed with {other}"))
}

/// `filling_with` is [`filling`] with what its watcher shares or starts by handed in. `now` is the clock of the
/// fill's wait for the relay: the fill reads the start and the end of that wait from it, and the watcher reads it
/// behind a record, so one limit on one clock binds both. [`filling`] hands the host's. `filling_with` calls
/// `spawn` once, where the watcher starts, to start it on a thread of the fill's scope or to return the system's
/// refusal.
pub(super) fn filling_with<C: Call>(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    given: &Given,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut (impl Write + Send),
    (now, spawn): (
        Shared<'_>,
        impl for<'s> FnOnce(
            &'s std::thread::Scope<'s, '_>,
            Box<dyn FnOnce() -> Result<bool, String> + Send + 's>,
        )
            -> std::io::Result<std::thread::ScopedJoinHandle<'s, Result<bool, String>>>,
    ),
) -> i32 {
    let (hold, pinned) = match held_state(exercise, state.into()) {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let exercise = &pinned;
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let armed = last_start(dir)
        .map_err(|error| format!("the state directory: {:?}", error.kind()))
        .and_then(|last| Ok((last, Armed::read(dir, base, last)?)));
    let (last, armed) = match armed {
        Ok(armed) => armed,
        Err(why) => return usage(&why),
    };
    if let Err(why) = armed_as(given, armed.as_ref()) {
        return usage(&why);
    }
    let behind_earlier = match instants::earlier(dir, base, last) {
        Ok(earlier) => earlier.is_some(),
        Err(why) => return usage(&why),
    };
    if behind_earlier && given.instant.is_some_and(Instant::held) {
        return usage(&unarmed_behind(given, armed.as_ref(), last));
    }
    let held = (exercise, hold, last);
    let relay = (given, Lines::Both);
    relaying(held, relay, connect, (clock, pause), out, (now, spawn))
}

/// `held_state` takes a fill's own hold of the state directory that `state` names, and returns it with
/// `exercise` pinned to the directory it holds: the fill reads and writes there, whatever the configured path
/// names later.
///
/// # Errors
///
/// The refusal of an input inside the state directory and of a state directory the fill cannot hold.
fn held_state(exercise: &Exercise, state: StateDir) -> Result<(std::fs::File, Exercise), String> {
    let mut inputs = vec![("WORKLOAD", exercise.workload.as_path())];
    if let Some((open, ledger)) = &exercise.peer {
        inputs.push(("PEER_OPEN", open.as_path()));
        inputs.push(("PEER_LEDGER", ledger.as_path()));
    }
    let hold = state.held(&exercise.base.state, &inputs)?;
    let mut pinned = exercise.clone();
    pinned.base.state = commands::pinned(&hold);
    Ok((hold, pinned))
}

/// `powered` is whether the cell's `fill` under the state `state` relays that state's hold behind the last
/// start `last` of the cycle in `dir`. It does where every one of these holds. The last start's open record is
/// a gated owner's. The writes record stands, and its header states the run and the cycle of `base`, `last` as
/// the start that created it, by that start's record, and `state`. Its hold was armed by a state and by no
/// point of a crash, which waits for a publication.
/// `powered` takes the header and the arming line by one reading of the record's prefix
/// ([`super::hold::standing_armed`]).
///
/// `powered` returns `Ok(false)` if either record is absent or the open record belongs to another owner.
/// `powered` returns `Ok(false)` if the writes header's run or cycle differs from `base` or its ordinal is below
/// `last`, or if another state or a crash point armed the hold.
///
/// # Errors
///
/// The reason, where the records leave open what the last start armed: an open record or a writes record that
/// does not read, a header that states `last` by another start record than the one that stands, and an arming
/// line that is not whole or names another instant than the header.
/// When the header matches the run and cycle of `base` but states a start above `last`, the records disagree
/// about which start was last.
/// A whole arming line matches the serialization of its parsed value byte for byte and contains exactly one
/// key, `armed` ([`super::hold::standing_armed`]).
pub(super) fn powered(state: State, (dir, base, last): At<'_>) -> Result<bool, String> {
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let open = opened(dir, last, &any_launch)?.map(|(open, _)| open);
    armed_behind(state, (dir, base, last), open.as_ref())
}

/// `armed_behind` is [`powered`] behind its read of the last start's open record: `open` is that record as one
/// reading gave it, and `None` where none stood. [`plain`] hands it the opening that it held to the session its
/// fill admitted, so that session and the owner's kind come from one reading of the record.
///
/// # Errors
///
/// As [`powered`], but for the open record's own.
fn armed_behind(
    state: State,
    (dir, base, last): At<'_>,
    open: Option<&Opening>,
) -> Result<bool, String> {
    let gated = |open: &Opening| matches!(open.composition, Composition::Cache { .. });
    if !open.is_some_and(gated) {
        return Ok(false);
    }
    let Some((header, armed)) = super::hold::standing_armed(dir)? else {
        return Ok(false);
    };
    let writer = header.ordinal;
    if (header.run.as_str(), header.cycle) != (base.run.as_str(), base.cycle) || writer < last {
        return Ok(false);
    }
    if writer > last {
        return Err(format!(
            "{WRITES} states the start {writer}, above the last start {last}"
        ));
    }
    header.created(dir)?;
    match armed {
        Ok(Some((armed, pointed))) if armed == header.instant => Ok(armed == state && !pointed),
        Ok(Some((armed, _))) => Err(format!(
            "{WRITES} states {} in its header and {} in its arming line",
            header.instant.name(),
            armed.name()
        )),
        Ok(None) | Err(_) => Err(format!("{WRITES} holds no whole arming line")),
    }
}

/// `filled_state` is the state of a fill that the words of `var` name to the gated module's reader. A state of
/// the open, a word of another list, an empty word and every word under the control arm name none.
fn filled_state(var: Var<'_>) -> Option<State> {
    match super::instant::worded(var) {
        Ok(super::instant::Word::State(state)) if !state.opens() => Some(state),
        _ => None,
    }
}

/// `plain` holds a fill that sends its acts with no watcher to a last start that armed no hold for its words:
/// the plain fill reads the records anew behind the answer of [`held_fill`], and a start may have published
/// its open in between. Its error is the error of the plain fill's connection: that fill has sent no act and
/// ends with exit 1, also for records that leave open what the last start armed, which end the first look with
/// exit 2.
/// `plain` is asked only for a fill whose words name a state of a fill, `state`, and whose first look read: it
/// holds the cycle's last start to `stood`, the last start that the first look read ([`held_fill_over`]), and
/// requires that start's open record to name `admitted.session`. It tells a later
/// start by its ordinal and not by its session: a start above `stood` is refused also where its open record
/// names the admitted session. The fill admits the open record of the last start behind that first look, so
/// `stood` is the start whose open record it admitted, or an earlier one where a start opened between the first
/// look and the admission, and that later start is refused here as well.
/// It reads that record once, holds it to the session and hands the same opening to the part of [`powered`]
/// behind the open record's read ([`armed_behind`]): the session the fill uses for `connect` and the owner's kind
/// that selects the arming come from one reading, so no open that leaves its name between two reads lets the
/// fill connect to an armed owner.
///
/// # Errors
///
/// `plain` returns an error if the last start armed `state`, if `last_start` fails, or if [`powered`] returns an
/// error.
/// It returns an error if the last start's open record is missing or names a session other than
/// `admitted.session`, and, with its own words, if the last start is another start than `stood`.
fn plain(
    (state, stood): (State, u64),
    exercise: &Exercise,
    admitted: &Opening,
) -> Result<(), String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let open = opened(dir, last, &any_launch)?.map(|(open, _)| open);
    if open.as_ref().map(|open| open.session) != Some(admitted.session) {
        return Err(format!(
            "start {last} holds no open record, or another than this fill admitted: the fill sent no act"
        ));
    }
    // A later start is told by its ordinal: its open record can name the admitted session.
    if stood != last {
        return Err(format!(
            "start {last} came to stand behind this fill's first look, which read start {stood}: the fill \
             sent no act"
        ));
    }
    match armed_behind(state, (dir, base, last), open.as_ref())? {
        false => Ok(()),
        true => Err(format!(
            "start {last} armed {} behind this fill's first look: the fill sent no act",
            state.name()
        )),
    }
}

/// `held_fill` is the cell's `fill` of `var` behind a gated owner's hold at a state of a fill: the fill of the
/// exercise `power-interruption`. The arm's word and the instant's word select it where they name such a state
/// ([`filled_state`]). Under its own hold of the state directory it then reads what the last start armed
/// ([`powered`]). Where that is the state `var` names, it sends the pattern as [`filling`] does at a point,
/// waits for the confirmed trip record of that start and state ([`super::point::synced`]), looks once whether
/// its connection to the owner has ended ([`Call::ending`]) and prints `INSTANT` with the state's word. An owner
/// that had ended at that look gives no line, and the fill exits 1 behind its call. A look that failed gives no
/// line either: the fill tells the look's words and exits 1. A connection that hands out no look is read as a look
/// that failed, with the words `the connection gives no look`. Where the last start armed
/// another state or none, it sends nothing and hands a connection back: the caller's fill is
/// the plain one, and that connection makes two further looks as the plain fill makes it ([`plain`]): one ahead of
/// the dial and one behind it, ahead of the fill's first act. Both looks hold the cycle's last start to the
/// one that this first look read, by its ordinal, so a later start ends the plain fill with exit 1 and no act
/// sent, also where its open record names the session the fill admitted. The look ahead of the dial ends the
/// fill with no connection made. The look behind the dial ends it behind a connection that `connect` made, whose
/// session check the cell's own connection has then sent and had answered: a request was sent there, and no act.
/// The two looks are asked only where the fill's words name a state of a fill; under every other word the
/// connection handed back is `connect` alone.
/// A first look that could not read, by an error of the fill's hold of the state directory or of the listing of
/// its starts, hands no connection back: the fill tells the look's words and exits 1, with no dial and no act.
/// Where that look fails on the state directory itself, the plain fill's own admission would have turned the
/// same directory down in its own words, with exit 2; under a word of a fill's state the fill ends at the first
/// look, with exit 1. Under no word of a fill's state nothing changes.
/// `held_fill` reads the words of `var` once, so the three looks judge the same state.
///
/// A fill that printed its `INSTANT` line exits 0 where every act was acknowledged and the fill wrote each act's
/// row of the ledger and its `FILLED` line, whichever of `FILLED` and `INSTANT` came first, and where a call ended
/// with no reply or at its limit; it exits 1 for another error of a call, and for a row of the ledger or a
/// `FILLED` line that it could not write. That call need not be the held act's: a suffix state can hold behind
/// the act's acknowledgment. While a
/// call is outstanding it takes a hold only where it reads the confirmed record inside the end of that call, and
/// behind a pattern it sent whole only inside one limit more. A record that it first reads at or behind a call's
/// end gives no `INSTANT`, and the fill exits 1, whether the call then ends at its limit or is acknowledged behind
/// the read. The one limit more behind a whole pattern counts from the last wait's take of the limit's lock, which
/// stands behind a turn of the watcher that is in flight: a hold that such a turn reads gives its line. The fill
/// exits 1 as well behind a whole pattern with no hold inside that limit, whose
/// `FILLED` line it printed, and where the trip record is another start's or state's. It exits 2 where the
/// standing fill does, and ahead of its connection for records that leave open what the last start armed. Where
/// a later look of the connection it hands back finds such records, or the arming, that fill exits 1.
/// When `filled_state(var)` returns `Some`, a missing or mismatched open record for the last start makes
/// the plain fill exit 1 before `connect` runs (see [`plain`]), and so does a last start other than the one
/// this first look read; where either comes to stand while `connect` runs, the fill exits 1 behind the dial
/// with no act sent.
///
/// # Errors
///
/// `connect`, unused, where the fill's words name no state of a fill; and, where they name one and the last
/// start's records select no hold of it, `connect` with one look of [`plain`] ahead of it and one behind it.
pub(crate) fn held_fill<C: Call, F, W: Write + Send>(
    var: Var<'_>,
    fill: (&Exercise, u32),
    connect: F,
    out: &mut W,
) -> Result<i32, impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String> + use<C, F, W>>
where
    F: FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
{
    let state = filled_state(var);
    held_fill_over(state, fill, connect, out, &clock_us).map_err(|(connect, looked)| {
        move |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
            if let Some(looked) = looked {
                plain(looked, exercise, opening)?;
            }
            let call = connect(exercise, pattern, opening)?;
            if let Some(looked) = looked {
                plain(looked, exercise, opening)?;
            }
            Ok(call)
        }
    })
}

/// `held_fill_over` is [`held_fill`] on the clock `now` for the fill's wait for its relay, with what its look
/// read beside the `connect` it hands back. The caller supplies the [`filled_state`] result for the fill's words
/// as `state`.
///
/// Where `state` is `None` it hands `connect` back with `None`: the fill's words name no state of a fill, and
/// the look read nothing. Where the look read the last start's records and found no arming of `state`, it hands
/// `connect` back with `state` and that start, the ordinal 0 of a history with no start among them: [`plain`]
/// holds the plain fill's looks to that start. Where the look could not read, by an error of [`held_state`] or
/// of `last_start`, it hands nothing back: it tells the look's words and returns exit 1, so the fill dials
/// nothing and sends no act. Records that leave open what the last start armed return exit 2.
pub(super) fn held_fill_over<C: Call, F>(
    state: Option<State>,
    (exercise, owner): (&Exercise, u32),
    connect: F,
    out: &mut (impl Write + Send),
    now: Shared<'_>,
) -> Result<i32, (F, Option<(State, u64)>)>
where
    F: FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
{
    let Some(state) = state else {
        return Err((connect, None));
    };
    let unread = |why: &str| {
        failed(&format!(
            "the fill's first look at what the last start armed could not read: {why}: the fill sent no act"
        ))
    };
    let (hold, pinned) = match held_state(exercise, StateDir::Of(owner)) {
        Ok(held) => held,
        Err(why) => return Ok(unread(&why)),
    };
    let exercise = &pinned;
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let last = match last_start(dir) {
        Ok(last) => last,
        Err(error) => return Ok(unread(&format!("the start history: {:?}", error.kind()))),
    };
    match powered(state, (dir, base, last)) {
        Ok(true) => {}
        Ok(false) => return Err((connect, Some((state, last)))),
        Err(why) => return Ok(usage(&why)),
    }
    let given = Given {
        instant: Some(Instant::Point(state)),
        ..Given::default()
    };
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    let held = (exercise, hold, last);
    let relay = (&given, Lines::Instant);
    Ok(relaying(
        held,
        relay,
        connect,
        timing,
        out,
        (now, |scope, watcher| {
            std::thread::Builder::new().spawn_scoped(scope, watcher)
        }),
    ))
}

/// `relaying` is the fill of an exercise that admitted it: the standing fill behind the last start `last`, in
/// the state directory that `hold` holds and `exercise` is pinned to, with the watcher that relays, in `lines`,
/// the record of the instant that the fill itself serves (`given`'s, and none beside an instant of the pass or
/// beside `late`), the wait for that relay, and the exits [`filling`] states. Under
/// [`Lines::Instant`] the standing fill writes its `FILLED` line to `out` as the watcher writes its own, its
/// relay bounds the watcher by the end of each call, and the watcher looks at the end of the fill's connection
/// ahead of its take of the word, where a look that failed ends the fill with exit 1 behind the look's words; under
/// [`Lines::Both`] it writes it to the process's standard output, and the watcher reads no limit while a call is
/// outstanding and takes no such look. `now` and
/// `spawn` are those of [`filling_with`].
/// Under [`Lines::Instant`] the fill drops the look's copy of the connection once it has closed the word.
fn relaying<C: Call>(
    (exercise, hold, last): (&Exercise, std::fs::File, u64),
    (given, lines): (&Given, Lines),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (clock, pause): Timing<'_>,
    out: &mut (impl Write + Send),
    (now, spawn): (
        Shared<'_>,
        impl for<'s> FnOnce(
            &'s std::thread::Scope<'s, '_>,
            Box<dyn FnOnce() -> Result<bool, String> + Send + 's>,
        )
            -> std::io::Result<std::thread::ScopedJoinHandle<'s, Result<bool, String>>>,
    ),
) -> i32 {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let noted = Noted {
        call: RefCell::new(None),
        under: RefCell::new(None),
        acked: Cell::new(0),
        sent: AtomicBool::new(false),
        word: OnceLock::new(),
        lost: AtomicBool::new(false),
        failed: RefCell::new(None),
    };
    let at: At<'_> = (dir, base, last);
    let (asked, finished) = (AtomicU64::new(0), AtomicBool::new(false));
    let (asking, done) = (&asked, &finished);
    let (sent, word) = (&noted.sent, &noted.word);
    let limit = &Mutex::new(None);
    let gone: &Mutex<Option<OwnLook>> = &Mutex::new(None);
    let departed = || (gone.lock().unwrap().as_ref()).map_or(Ok(false), |look| look());
    let unrelayed = &noted.lost;
    let half = asks_behind(exercise.keys);
    // The instant that the fill itself serves: at an instant of the pass it serves none, and at `late` none.
    let instant =
        (given.instant).filter(|instant| instant.pass().is_none() && *instant != Instant::Late);
    let ask = (instant == Some(Instant::Streaming)).then_some((at, half, asking));
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let opening = match opened(dir, last, &any_launch) {
        Ok(open) => open.map(|(open, _)| open),
        Err(why) => return usage(&why),
    };
    let session = opening.as_ref().and_then(|open| open.session);
    let succeeds = |open: &Opening| super::super::cell::returned::succeeded(exercise, open);
    let second = match opening.as_ref().map(succeeds).transpose() {
        Ok(successor) => successor.flatten().is_some(),
        Err(why) => return usage(&why),
    };
    if second {
        let ahead = Book::open(dir, &exercise.header()).and_then(|book| {
            let written = book.is_some_and(|(ledger, _)| !ledger.lines.is_empty());
            let claims = ordinals(dir, SECOND)
                .map_err(|error| format!("the second fill's records: {:?}", error.kind()))?;
            match (written, claims.first()) {
                (true, None) => Ok(()),
                (false, _) => Err("the ledger holds no act of the first pattern".to_owned()),
                (true, Some(&claimed)) => Err(format!(
                    "{} stands: a second fill connected, and its owner may hold an act that the ledger lacks",
                    record_name(SECOND, claimed)
                )),
            }
        });
        if let Err(why) = ahead {
            return usage(&why);
        }
    }
    let begun = exercise
        .snapshot()
        .and_then(|workload| commands::patterned(exercise, &workload));
    match begun {
        Ok((_, stands)) if !stands || second => {}
        Ok(_) => return usage(commands::PATTERN_STANDS),
        Err(why) => return usage(&why),
    }
    let noting = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        let another = || {
            format!("another start than start {last} opened behind the read of its armed record")
        };
        let stands =
            || last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()));
        let armed = opened(dir, last, &any_launch)?.map(|(open, _)| open.session);
        if stands()? != last || armed != Some(opening.session) || opening.session != session {
            return Err(another());
        }
        let call = connect(exercise, pattern, opening)?;
        if stands()? != last {
            return Err(another());
        }
        if lines == Lines::Instant {
            // A connection that hands out no look gives no knowledge of its owner's end, so the look that stands
            // in its place fails: no line comes with no look.
            let none = || Box::new(|| Err("the connection gives no look".to_owned())) as OwnLook;
            *gone.lock().unwrap() = Some(call.ending().unwrap_or_else(none));
        }
        *noted.call.borrow_mut() = Some(call);
        *noted.under.borrow_mut() = Some((pattern.clone(), opening.session));
        let claim = second.then(|| {
            let base = &exercise.base;
            let line = json!({"form": FORM, "run": base.run, "cycle": base.cycle, "ordinal": last});
            (dir, record_name(SECOND, last), format!("{line}\n"))
        });
        Ok(Relay {
            ask,
            claim,
            ..match lines {
                Lines::Instant => Relay::bounding(&noted, (limit, now, base.limit_s)),
                Lines::Both => Relay::over(&noted),
            }
        })
    };
    let out = &Mutex::new(out);
    let (standing, behind, relayed) = std::thread::scope(|threads| {
        // The standing fill tells its own failure, and that write can block. Its lines are held until `ended` has
        // closed the word, also where the scope unwinds, so no watcher takes the word behind a failure that is told.
        let held = Deferred::begin();
        let ended = Ended(done, word);
        let watcher = instant.map(|instant| {
            let (asks, ends) = ((asking, sent), (done, word));
            Box::new(move || {
                let of = (instant, session, exercise.keys);
                let relayed = watched(
                    at,
                    of,
                    asks,
                    ends,
                    (limit, now, &departed),
                    (lines, &mut InTurn(out)),
                );
                unrelayed.store(relayed.is_err(), Ordering::Release);
                relayed
            })
        });
        // A watcher that the system gave no thread ends the fill ahead of the standing fill, which sends the
        // pattern: the error stands in the slot of the relay, and the fill exits 1 behind it.
        let watcher = match watcher.map(|body| spawn(threads, body)).transpose() {
            Ok(watcher) => watcher,
            Err(error) => {
                let unstarted = format!("the fill's watcher: no thread: {:?}", error.kind());
                return (0, Ok(()), Err(unstarted));
            }
        };
        let standing = match given.leaves {
            // The held fill's `given` is built with no leave (`held_fill_over`) and reads no leave word. This arm
            // stands first, so no fill under `Lines::Instant` reaches `stopping_short`, whose `FILLED` line goes
            // to the process's standard output.
            _ if lines == Lines::Instant => commands::filled_to(exercise, noting, &mut InTurn(out)),
            false => commands::filled(exercise, noting),
            true => commands::filled_by(exercise, noting, |call, book, (.., session), acts| {
                stopping_short(call, book, session, acts)
            }),
        };
        let behind = match (standing, instant) {
            (0, None) => noted.session().and_then(|session| {
                let counted = (noted.acked.get(), session);
                settled(at, counted, (&mut *clock, &mut *pause))
            }),
            (0, Some(Instant::Streaming)) if asking.load(Ordering::Acquire) == 0 => {
                Err("the fill published no ask for the owner's record".to_owned())
            }
            (0, Some(Instant::Streaming)) => streamed(exercise, given, &noted, pause),
            _ => Ok(()),
        };
        if let (0, Ok(()), Some(watcher)) = (standing, &behind, &watcher) {
            let end = {
                let mut limit = limit.lock().unwrap_or_else(PoisonError::into_inner);
                *limit.insert(window(&mut || now(), base.limit_s).unwrap_or(0))
            };
            while !watcher.is_finished() && inside(now(), end) {
                std::thread::sleep(WATCH);
            }
        }
        drop(ended);
        // The watcher needs the look's copy of the connection only while the word is open, and `ended` closed it.
        drop(gone.lock().unwrap_or_else(PoisonError::into_inner).take());
        drop(held);
        // The payload of a watcher's panic is forgotten: its drop is the watcher's own code, and a drop that
        // panicked or blocked here would defeat the exit that the join gives.
        let relayed = watcher.map_or(Ok(false), |watcher| match watcher.join() {
            Ok(relayed) => relayed,
            panicked => {
                kept_threads::forget_payload(panicked);
                Err("the fill's watcher ended in a panic".to_owned())
            }
        });
        (standing, behind, relayed)
    });
    drop(hold);
    let relayed = match relayed {
        Ok(relayed) => relayed,
        Err(why) => return failed(&why),
    };
    // The watcher relays only where it took the word, and a call's error closes the word where it is open: beside
    // a relayed instant each error of a call found the word taken.
    let cut = (noted.failed.into_inner()).filter(|(why, _)| unanswered(why));
    match (instant, standing, behind) {
        (None, 0, Err(why)) => failed(&why),
        (None, exit, _) => exit,
        (Some(_), 0, Ok(())) if relayed => 0,
        (Some(_), 0 | 1, behind) if relayed && cut.is_some() => {
            if let Err(why) = behind {
                told(format_args!("{why}"));
            }
            if cut.is_some_and(|(_, written)| !written) {
                told(format_args!(
                    "the fill was cut behind its instant and ahead of a request: that call lost no reply"
                ));
            }
            0
        }
        (Some(_), 0, Err(why)) => failed(&why),
        (Some(_), 0, Ok(())) => {
            failed("the fill sent every act and relayed no record of the instant inside its limit")
        }
        (Some(_), exit, _) => exit,
    }
}

/// Whether `record` names a range that the watch of its start did not write: a watch takes the ranges of a fill
/// in flight only while it is armed with a held instant of a write, and `instant` is what the start was armed
/// with, `None` for a start with no armed record. `check` refuses such a record of an interrupted start
/// ([`Interrupted::read`]), and `settle` refuses it of the start it runs behind, which was armed with `late`,
/// so the two commands agree on it.
pub(super) fn ranged_unheld(record: &Record, instant: Option<Instant>) -> bool {
    let held = instant.is_some_and(|instant| instant.held() && instant.pass().is_none());
    !record.ranges.is_empty() && !held
}

/// The start that a cycle's last start stands behind, the interrupted one: its session, what it was armed with,
/// the record its owner left, and, for `check` behind a start that was armed with `late`, the settle record
/// that stands for it.
/// `reuse` reads no settle record, and behind any other start `check` reads none, so an exercise that arms no
/// start with `late` rests on none.
pub(super) struct Interrupted {
    pub(super) ordinal: u64,
    pub(super) session: Option<u64>,
    pub(super) armed: Option<Armed>,
    pub(super) record: Option<Record>,
    pub(super) settled: Option<Settled>,
}

impl Interrupted {
    /// `read` returns the start that `last` stands behind: the latest earlier start with an accepted open, where
    /// that start's own end record reads no clean stop.
    ///
    /// For the accepted open selected by [`instants::earlier`], `read` requires start and tenure records for the
    /// same ordinal.
    ///
    /// # Errors
    ///
    /// `read` returns the refusal of a record it reads, and an error for an owner's record of another session
    /// than the start's open names. It returns an error for a record whose act in flight is neither a fill nor
    /// an invalidation, an answer's and a hold's alike: the owner's wire counts those two in flight and no
    /// other act, so no watch writes a `get` there. The refusal names the record and none of its text. It returns an error for a hold's record, one with no ask's number, that the
    /// watch of that start writes at no hold: of a start that holds no armed record, of a start whose armed
    /// record names another word than the hold's, `streaming` among them, and of a start that stands behind an
    /// earlier start, as [`instants::earlier`] finds one. Only an owner that was armed with a held instant holds,
    /// at that instant's word, its command lodges the armed record ahead of its tenure, and a tenure behind an
    /// earlier start arms no hold.
    ///
    /// A record that names a range, an answer's and a hold's alike, is a claim that the watch of its start was
    /// armed, as a hold's record is: the watch takes the ranges of a fill in flight only while it is armed. So
    /// `read` returns an error for such a record where its start holds no armed record with a held instant,
    /// where its start stands behind an earlier start, as for a hold's record, and where the record states no
    /// fill in flight. An answer to an ask stands with no armed record, since a fill with no instant asks, and
    /// names a range only where an armed watch could have written it. A record that states a pass claims that its
    /// start was armed at an instant of the pass, an answer's and a hold's alike, and `read` returns an error for it
    /// where the armed record shows no such instant or the start stands behind an earlier one.
    /// [`Interrupted::halved`] holds the third
    /// condition of the arming, the count of acknowledged acts, for a reader that has the count of keys.
    ///
    /// `read` adds the ordinal and accepted-open context to errors from `started`. It reads every record but
    /// the settle record, which [`Interrupted::with_settle`] reads for `check`.
    fn read(dir: &Path, base: &Base, last: u64) -> Result<Option<Self>, String> {
        use super::super::cell::exercise::{entered, started};
        let Some((ordinal, opening)) = instants::earlier(dir, base, last)? else {
            return Ok(None);
        };
        started(dir, ordinal, base)
            .map_err(|why| format!("start {ordinal} holds an accepted open record: {why}"))?;
        if !entered(dir, ordinal, base)? {
            return Err(format!(
                "start {ordinal} holds an accepted open record and no tenure record"
            ));
        }
        if end_status(dir, ordinal, base)? == Some(0) {
            return Ok(None);
        }
        let record = Record::read(dir, base, ordinal)?;
        if let Some(record) = &record
            && Some(record.session) != opening.session
        {
            return Err(format!(
                "{} names another session than the open of its start",
                record_name("instant", ordinal)
            ));
        }
        let armed = Armed::read(dir, base, ordinal)?;
        let name = record_name("instant", ordinal);
        if let Some(record) = &record {
            flown(record, ordinal)?;
        }
        let hold = record.as_ref().filter(|record| record.ask.is_none());
        if let Some(hold) = hold {
            let Some(armed) = &armed else {
                return Err(format!(
                    "{name} states a hold, and start {ordinal} holds no armed record"
                ));
            };
            if armed.instant.word() != hold.instant {
                return Err(format!(
                    "{name} states a hold at {}, and start {ordinal} was armed with {}",
                    hold.instant,
                    armed.instant.word()
                ));
            }
        }
        let ranged = record.as_ref().filter(|record| !record.ranges.is_empty());
        let passed = record.as_ref().filter(|record| record.pass.is_some());
        let on_pass = (armed.as_ref()).is_some_and(|armed| armed.instant.pass().is_some());
        if passed.is_some() && !on_pass {
            return Err(format!(
                "{name} states a pass, and start {ordinal} holds no armed record of an instant of the pass"
            ));
        }
        let instant = armed.as_ref().map(|armed| armed.instant);
        if (record.as_ref()).is_some_and(|record| ranged_unheld(record, instant)) {
            return Err(format!(
                "{name} names a range, and start {ordinal} holds no armed record of a held instant"
            ));
        }
        // A hold's record and a record that names a range or a pass each claim that the start's watch was armed.
        let claim = match (hold, ranged, passed) {
            (Some(_), ..) => Some("states a hold"),
            (None, Some(_), _) => Some("names a range"),
            (None, None, Some(_)) => Some("states a pass"),
            (None, None, None) => None,
        };
        if let Some(claim) = claim
            && let Some((before, _)) = instants::earlier(dir, base, ordinal)?
        {
            return Err(format!(
                "{name} {claim}, and start {ordinal} stands behind start {before}, where a tenure arms no hold"
            ));
        }
        let filling = |record: &Record| {
            (record.in_flight.as_ref()).is_some_and(|flight| flight.op == Op::Fill.word())
        };
        if ranged.is_some_and(|record| !filling(record)) {
            return Err(format!(
                "{name} names a range and states no fill in flight, whose ranges alone a watch takes"
            ));
        }
        Ok(Some(Self {
            ordinal,
            session: opening.session,
            armed,
            record,
            settled: None,
        }))
    }

    /// `with_settle` reads for `check`, behind a start that was armed with `late`, the settle record of that
    /// start. Behind every other start it reads none, so a settle record there is never read. It returns
    /// the start beside the refusal of a settle record that does not read: the start then holds none, as
    /// where none stands, and the caller names the refusal beside what its rules count, so a settle
    /// record that does not read ends no history ahead of that count.
    fn with_settle(mut self, dir: &Path, base: &Base) -> (Self, Option<String>) {
        let mut refusal = None;
        if self.instant() == Some(Instant::Late) {
            match Settled::read(dir, base, self.ordinal) {
                Ok(settled) => self.settled = settled,
                Err(why) => refusal = Some(why),
            }
        }
        (self, refusal)
    }

    /// `all` returns the interrupted starts of the cycle, oldest first, where `last` itself stands behind an
    /// interruption. Each accepted open with an ordinal in `2..last` for which `clean` returns `false`
    /// contributes the start that [`Interrupted::read`] finds behind it, if any. `all` places the start behind
    /// `last` at the end of the list.
    ///
    /// It resolves `last`'s own interruption first. Where `clean` returns `true` for `last`, or
    /// [`Interrupted::read`] returns `None` for `last`, `all` returns an empty list before reading an older
    /// interruption's records.
    ///
    /// Between its listing of the open records and its read of the first it runs the thread's
    /// [`instants::LISTED`] hook, which holds nothing unless a case installed one.
    ///
    /// # Errors
    ///
    /// `all` returns the failure of the listing, the refusal of a record it reads, and an error for an open
    /// record that the listing named and that is absent at its read: the list would then be a part of the
    /// cycle's interruptions. An open record that stands and reads refused is skipped.
    pub(super) fn all(
        dir: &Path,
        base: &Base,
        (last, opening): (u64, &Opening),
    ) -> Result<Vec<Self>, String> {
        if clean(dir, last, opening, base)? {
            return Ok(Vec::new());
        }
        let Some(latest) = Self::read(dir, base, last)? else {
            return Ok(Vec::new());
        };
        let any_launch = Base {
            launch: None,
            ..base.clone()
        };
        let mut interrupted: Vec<Self> = Vec::new();
        let unlisted = |error: std::io::Error| format!("the open records: {:?}", error.kind());
        let mut opens = ordinals(dir, "open").map_err(unlisted)?;
        opens.retain(|ordinal| (2..last).contains(ordinal));
        opens.sort_unstable();
        opens.dedup();
        instants::listed("interruptions");
        for ordinal in opens {
            let Some((accepted, _)) = opened(dir, ordinal, &any_launch)? else {
                return Err(format!(
                    "{} left its name behind the listing of the open records",
                    record_name("open", ordinal)
                ));
            };
            if accepted.open == Opened::Refused {
                continue;
            }
            if !clean(dir, ordinal, &accepted, base)? {
                interrupted.extend(Self::read(dir, base, ordinal)?);
            }
        }
        interrupted.push(latest);
        Ok(interrupted)
    }

    fn instant(&self) -> Option<Instant> {
        self.armed.as_ref().map(|armed| armed.instant)
    }

    /// `halved` holds the start's record to [`halfway`] of `keys` keys where it is a hold's record or names a range.
    /// The record of a hold of the pass is none of these: a command orders that hold, whatever the count of the
    /// acknowledged acts.
    /// `reuse` and `check` call it with their exercise's count of keys, which the owner's command hands its watch,
    /// for each interrupted start whose record they read. The watcher of a fill holds a hold's record to the same
    /// count ahead of its relay.
    ///
    /// # Errors
    ///
    /// `halved` returns the error of [`halfway`] for such a record.
    fn halved(&self, keys: u64) -> Result<(), String> {
        let claims = |record: &&Record| {
            let parked = record.ask.is_none() && record.pass.is_none();
            parked || !record.ranges.is_empty()
        };
        let claim = self.record.as_ref().filter(claims);
        claim.map_or(Ok(()), |record| halfway(record, self.ordinal, keys))
    }

    /// The count of the ranges that the start's hold names: 0 for a start whose record is an answer to an ask,
    /// whatever range that answer names. The owner of the recovery adopts the ranges of a hold's record alone, as
    /// [`instants::Watch::of`] reads them, and its answers count those, so `reuse` and `check` count the same
    /// ranges: an answer is a snapshot of a tenure that served on, and its range is none for a reuse to cover.
    pub(super) fn ranges(&self) -> u64 {
        let hold = (self.record.as_ref()).filter(|record| record.ask.is_none());
        hold.map_or(0, |record| record.ranges.len() as u64)
    }
}

/// The record `cell-reuse.<ordinal>` of a `reuse` behind start `ordinal`: the interrupted start, the count of
/// keys read (those whose last ledger row is a fill), those keys in the order the pass read them, the count of
/// hits with the pattern's exact bytes, the keys
/// whose hit held other bytes, the keys that missed, and the counts of the ranges that the interrupted start's
/// hold recorded, as [`Interrupted::ranges`] counts them, and of those the owner states covered. A record
/// with no member `keys` is no reuse record: its reader refuses it. A `reuse`
/// behind a start that was armed with `late` also names the keys whose read the owner answered with an error
/// and those whose refill it answered with no acknowledgment, and counts in `acked` the refills the owner
/// acknowledged; the record of every other `reuse` holds none of the three members.
///
/// `pass` states where the ledger stood around the pass, as two counts of its rows: the count when the pass
/// took the ledger's lock, ahead of its first request, and the count behind the last refill that the owner
/// acknowledged to the pass, which is the refill ahead of the coverage answer that the record states. The
/// pass appends one row behind each acknowledged refill and holds the ledger's lock from its first count to
/// its last row, so no other command's row stands between the two, and the rows between them are the pass's
/// own refills: [`backed`] counts a credited key's row between them alone. A record with no `pass` does not
/// say which rows its pass wrote, and its reader refuses it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reused {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) earlier: Option<u64>,
    pub(crate) read: u64,
    pub(crate) keys: Vec<u64>,
    pub(crate) exact: u64,
    pub(crate) other: Vec<u64>,
    pub(crate) missed: Vec<u64>,
    pub(crate) ranges: u64,
    pub(crate) covered: u64,
    pub(crate) pass: [u64; 2],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unanswered: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unacked: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) acked: Option<u64>,
}

impl Reused {
    /// `read` returns the reuse record of start `ordinal` in `exercise`'s state directory, held as
    /// [`instants::recorded`] holds a record of the cycle, and `None` where no entry stands at that name. Its
    /// bound follows the exercise's count of keys: a pass lists each key it read, and each key that missed a
    /// second time, so beside [`state::TEXT_LIMIT`] the bound holds two lists of `exercise.keys` keys, each key
    /// below that count with a comma behind it. A pass reads the filled keys of a ledger of the exercise's
    /// pattern alone, so `reusing` publishes no record that this reader refuses for its length.
    ///
    /// # Errors
    ///
    /// `read` returns an error that names the record and none of its text: for an entry it cannot read, one
    /// longer than the bound among them, for text that is no JSON object, for a record of another form, run,
    /// cycle or ordinal, for one that states no member `pass`, which the error names and of which it says no
    /// more, for one that lacks another member or holds one outside the type,
    /// and for text that is another than [`instants::line`]'s rendering of the record read. It reads through
    /// [`instants::recorded_within`], which refuses a record that lacks a member without the member's name:
    /// behind that refusal alone `read` looks at the entry a second time, for the member `pass`.
    pub(super) fn read(exercise: &Exercise, ordinal: u64) -> Result<Option<Self>, String> {
        let (base, name) = (&exercise.base, record_name("reuse", ordinal));
        let key = exercise.keys.to_string().len() + 1;
        let keys = usize::try_from(exercise.keys).unwrap_or(usize::MAX);
        let limit = state::TEXT_LIMIT.saturating_add(keys.saturating_mul(2 * key));
        let read = instants::recorded_within(&base.state, "reuse", ordinal, base, limit);
        // A record that states no `pass` does not say which rows of the ledger its pass wrote. The reader
        // refuses it as a record of this cycle that lacks a member, in the words below, and the refusal here
        // names the member. It says nothing of who wrote the record: every record that lacks the member
        // reads these words, whatever else it lacks.
        let lacking = format!("{name} holds other members than its kind's");
        let unpassed = || {
            let entry = state::read_bounded(&base.state, &name, limit)
                .ok()
                .flatten();
            let value = entry.and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            value.is_some_and(|value| value.get("pass").is_none())
        };
        read.map_err(|why| match why == lacking && unpassed() {
            true => format!(
                "{name} states no member `pass`, the ledger's rows around its pass, and a record without \
                 the member gives no result"
            ),
            false => why,
        })
    }
}

/// `stated` returns the number of ranges the owner reports as covered.
///
/// # Errors
///
/// `stated` returns an error if `reuse` is `None`, `Some(reuse.earlier) != tally.earlier`,
/// `reuse.ranges != tally.ranges`, or `reuse.covered > reuse.ranges`.
pub(super) fn stated(reuse: Option<instants::Reuse>, tally: &Reused) -> Result<u64, String> {
    let Some(reuse) = reuse else {
        return Err("the owner's answer states nothing of an earlier start's ranges".to_owned());
    };
    if Some(reuse.earlier) != tally.earlier || reuse.ranges != tally.ranges {
        return Err(format!(
            "the owner's answer states {} ranges of start {}, and the reuse reads {} ranges of start {:?}",
            reuse.ranges, reuse.earlier, tally.ranges, tally.earlier
        ));
    }
    if reuse.covered > reuse.ranges {
        return Err(format!(
            "the owner's answer states {} of {} ranges covered",
            reuse.covered, reuse.ranges
        ));
    }
    Ok(reuse.covered)
}

/// The record `cell-missed.<ordinal>` of the checks of start `ordinal`: the SHA-256 of that start's record as
/// the standing check's selection read it, the session of that start's accepted open and the keys whose
/// first read by a standing check of the start missed and that the check was about to refill, each once and
/// in rising order. Beside each key stands the count of the ledger's rows as the latest check that missed it
/// read them under the lock: a row at or past that count was appended behind that miss. [`checking`] has
/// its standing check write the record under the ledger's lock, ahead of the first refill's send
/// ([`Missed::noted`]), so a key of the record is one that a check missed, whether or not a refill of it was
/// sent or acknowledged. Behind an acknowledged refill the key is served, so a later `check` of the start
/// reads a hit where this one read the miss of a fill that the recovery owed. The record stays behind the
/// command's publication, and each later `check` of the start judges its keys beside its own reads
/// ([`judged`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Missed {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    started: String,
    session: u64,
    keys: BTreeMap<u64, u64>,
}

impl Missed {
    /// `read` returns the keys that the record of start `ordinal` names, each with the count of the ledger's
    /// rows at its latest miss, held as [`instants::recorded`] holds a record of the cycle, and no key where
    /// no entry stands at that name. `launch` is the digest of the start's record that the check judges by.
    /// The bound follows the exercise's count of keys, as the bound of [`Reused::read`] does: beside
    /// [`state::TEXT_LIMIT`] it holds one list of `exercise.keys` keys, each a key below that count in two
    /// quotes with a colon, a count of rows of at most 20 digits and a comma behind it.
    ///
    /// # Errors
    ///
    /// `read` returns an error that names the record and none of its text: each error of
    /// [`instants::recorded_within`], a record that states another start record than `launch`, which another
    /// launch at the same ordinal left, a record that names another session than `session`, the session of the
    /// start's accepted open, and a record that names a key at or above the exercise's count of keys. A record
    /// that stands and does not read is refused, and never read as one that names no key.
    fn read(
        exercise: &Exercise,
        (ordinal, launch): (u64, &str),
        session: u64,
    ) -> Result<BTreeMap<u64, u64>, String> {
        let base = &exercise.base;
        let key = exercise.keys.to_string().len() + 24;
        let keys = usize::try_from(exercise.keys).unwrap_or(usize::MAX);
        let limit = state::TEXT_LIMIT.saturating_add(keys.saturating_mul(key));
        let kind = instants::MISSED;
        let record: Option<Self> =
            instants::recorded_within(&base.state, kind, ordinal, base, limit)?;
        let Some(record) = record else {
            return Ok(BTreeMap::new());
        };
        let name = record_name(kind, ordinal);
        if record.started != launch {
            return Err(format!(
                "{name} states another start record than the one that this check judges start {ordinal} by"
            ));
        }
        if record.session != session {
            return Err(format!(
                "{name} names session {}, and start {ordinal} opened under session {session}",
                record.session
            ));
        }
        if (record.keys.last_key_value()).is_some_and(|(key, _)| *key >= exercise.keys) {
            return Err(format!(
                "{name} names a key that the exercise's pattern does not hold"
            ));
        }
        Ok(record.keys)
    }

    /// `placed` holds each count of `keys`, the keys of the record of start `ordinal`, to `ledger`: the count
    /// lies between 1 and the ledger's rows, and the ledger cut at it ends for the key with a fill. A check
    /// records a key only where the key's last row is a fill, at the count of the rows that it read, so a
    /// count that the ledger cannot hold, or at which the key was no filled key, is no count of a check.
    ///
    /// # Errors
    ///
    /// An error that names the record and the first such key.
    fn placed(keys: &BTreeMap<u64, u64>, ledger: &Ledger, ordinal: u64) -> Result<(), String> {
        for (key, rows) in keys {
            let rows = usize::try_from(*rows).ok();
            let rows = rows.filter(|rows| (1..=ledger.lines.len()).contains(rows));
            let last = rows.and_then(|rows| {
                let read = ledger.lines[..rows].iter().rev();
                read.into_iter().find(|line| line.key == *key)
            });
            if !last.is_some_and(|line| line.op == Op::Fill) {
                return Err(format!(
                    "{} names key {key} at a count of rows at which the ledger holds no fill of it",
                    record_name(instants::MISSED, ordinal)
                ));
            }
        }
        Ok(())
    }

    /// `noted` writes the record of start `ordinal` with `keys`, each at the count of the rows of `ledger`,
    /// the ledger as the calling check read it, beside the keys that the record already names, by one
    /// replacing publication. A key that the record names already takes that count, the one at its latest
    /// miss. The standing check calls it under the ledger's lock, so one writer at a time reads the record and
    /// writes it.
    ///
    /// # Errors
    ///
    /// The error of [`Missed::read`] for a record that stands, a record of another launch among them, the
    /// error of [`Missed::placed`] for a count that `ledger` does not hold, and the kind of the publication's
    /// error with the record's name. Behind an error of the read or of a count the record that stood is the
    /// one that stands.
    fn noted(
        exercise: &Exercise,
        (ordinal, launch): (u64, &str),
        (session, ledger): (u64, &Ledger),
        keys: &[u64],
    ) -> Result<(), String> {
        let base = &exercise.base;
        let mut all = Self::read(exercise, (ordinal, launch), session)?;
        let rows = ledger.lines.len() as u64;
        all.extend(keys.iter().map(|key| (*key, rows)));
        Self::placed(&all, ledger, ordinal)?;
        let record = Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            started: launch.to_owned(),
            session,
            keys: all,
        };
        let name = record_name(instants::MISSED, ordinal);
        state::publish(&base.state, &name, instants::line(&record).as_bytes())
            .map_err(|error| format!("{name}: {:?}", error.kind()))
    }
}

/// `spent` refuses a `reuse` behind start `last` whose one attempt is made: an entry stands at the name of
/// that start's reservation (`cell-reuse-attempt.<last>`) or of its reuse record (`cell-reuse.<last>`).
/// [`reusing_with`] asks it at its head, behind the read that names the last start and ahead of the ledger's
/// opening, so a refused repeat changes no entry, the ledger's tail among them. A reuse record that stands
/// ends the attempt in the reservation's words, whatever it names and whether it reads: a pass never runs
/// over a standing record, so no record of an earlier pass stands in for a later pass that a signal cut.
/// The look reads the presence of the two names alone and opens neither entry.
///
/// # Errors
///
/// The words of [`once`] with the name that stands, the reservation's first. A name whose lookup fails with
/// another error than an absent entry is taken as standing.
fn spent(dir: &Path, last: u64) -> Result<(), String> {
    let stands = |kind: &str| {
        let name = record_name(kind, last);
        let entry = std::fs::symlink_metadata(dir.join(&name));
        let absent = matches!(entry, Err(error) if error.kind() == std::io::ErrorKind::NotFound);
        (!absent).then_some(name)
    };
    let stood = stands(ATTEMPT).or_else(|| stands("reuse"));
    stood.map_or(Ok(()), |name| Err(once(&name, last)))
}

/// The refusal of a `reuse` behind start `last` beside `name`, the entry that shows its one attempt made.
fn once(name: &str, last: u64) -> String {
    format!(
        "{name} stands: a reuse behind start {last} has made its attempt, and a start takes one reuse"
    )
}

/// `attempted` reserves the one attempt of `reuse` behind start `last`: it lodges `cell-reuse-attempt.<last>`
/// as a second `fill` lodges its claim under [`SECOND`], with that record's line and by the same writer, which
/// leaves an entry that stands at the name as it is. [`reusing_with`] calls it under the ledger's lock, which
/// its [`Book`] holds from its read of the ledger and under which the pass appends its first row, behind its
/// dial and its second look at the last start and right ahead of its first request: a `reuse` that ends ahead
/// of it spends nothing. An error of the directory's sync behind the reservation's link spends the attempt
/// though no request was sent. A `reuse` that finds the reservation or a reuse record at its head is refused there
/// ([`spent`]), and a pass that ended ahead of its record has left its reservation, which `check` reads
/// ([`cut_short`]).
///
/// # Errors
///
/// `attempted` names the record: with the words of [`once`] where an entry holds its name, a reservation
/// or any other entry, and else with the kind of the write's error, an entry at the staging name among them.
fn attempted(dir: &Path, base: &Base, last: u64) -> Result<(), String> {
    let name = record_name(ATTEMPT, last);
    let line = json!({"form": FORM, "run": base.run, "cycle": base.cycle, "ordinal": last});
    let lodged = state::lodged_first(dir, &name, format!("{line}\n").as_bytes());
    lodged.map_err(|error| match state::replaced(&error) {
        true => once(&name, last),
        false => format!("{name}: {:?}", error.kind()),
    })
}

/// `cut_short` names the pass of `reuse` that left no record, where one did: the lowest start up to `last` that
/// holds a reservation ([`attempted`]) and under whose reuse record's name no entry stands. A pass ended
/// there between its reservation and the publication of its record, and a second `reuse` behind that start
/// is refused, so no record will hold what the pass read.
///
/// Only an absent entry reads as absent. Where the lookup of the reuse record's name fails otherwise, it
/// shows neither a record nor the lack of one: that is the refusal of its start, in the place of the lowest
/// start as the lack of a record is.
///
/// Such a pass withholds the result at whichever start it ran, the judged one and each one below it. A pass
/// at an earlier start can have read a miss, or other bytes, of a key that the next owner then serves right:
/// two owners can answer one key differently with no refill between them, and nothing keeps the answer of a
/// pass that left no record. A failure that stands without the pass still stands beside the refusal: the two
/// standing failures, a hit with other bytes that a record names and a miss that the rules counted
/// (PROVEN-MISS).
///
/// # Errors
///
/// The failure of the listing of the reservations.
pub(super) fn cut_short(dir: &Path, last: u64) -> Result<Option<String>, String> {
    let unlisted = |error: std::io::Error| format!("the reservations of reuse: {:?}", error.kind());
    let mut reserved = ordinals(dir, ATTEMPT).map_err(unlisted)?;
    reserved.retain(|start| *start <= last);
    reserved.sort_unstable();
    for start in reserved {
        let name = record_name("reuse", start);
        match std::fs::symlink_metadata(dir.join(&name)) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Some(format!(
                    "start {start} holds the reservation of a reuse and no reuse record: no record holds \
                     what its pass read"
                )));
            }
            Err(error) => {
                return Ok(Some(format!(
                    "start {start} holds the reservation of a reuse, and the lookup of its reuse record \
                     fails: {name}: {:?}",
                    error.kind()
                )));
            }
        }
    }
    Ok(None)
}

/// `tried` reads each of `keys` once in order, leaves a key that misses as it is and refills a key whose hit holds
/// the pattern's bytes at its row's version. It notes each key in the tally ahead of the key's read, in that
/// order. It ends at the first hit with other bytes. With `covering` it asks
/// the owner behind each refill, each ask with a limit of its own read from `covering`'s clock and a wait on the
/// host's clock between two reads for its answer, and ends once the owner states every range covered. With
/// `late` it takes each answer as it comes: a read that the owner answers with an error and a refill that it
/// answers under the open record's session with an error or a refusal are noted, take no ledger row and do not
/// end the pass. The owner of a tenure that was given `late` answers a read that failed its integrity check as
/// a hit with no bytes, and no such read with an error, so the pass ends at it as at every hit with other bytes.
/// That answer is the one to the first read of a damaged object: a later read of its key is a miss, which the
/// pass notes and reads on behind.
///
/// With `taking`, the pass of a first tenure in the form `killed`, it asks for the owner's record around each
/// refill until it takes one. It publishes the ask ahead of the refill and waits for no answer, sends the
/// refill, and behind the refill's reply, whatever that reply reads, waits for the record that states the
/// ask's number through [`answered`]: one limit for each ask, read from `taking`'s clock behind the reply, and
/// a wait on the host's clock between two reads. The owner looks for an ask at a turn's end, at most once in
/// [`instants::ASK_PERIOD_US`], so a record that it writes while the refill's write is outstanding names that
/// write. The pass takes the first record that names a payload write or a metadata command outstanding,
/// whatever the record counts of the command table's commands: it holds the record to
/// [`late_completion::disagreeing`], prints `ASKED` with the record and `INSTANT late` on a line of its own,
/// puts the record in `taking`'s place and asks no more, so that record stays the owner's last one. A record
/// that names neither is passed over, and the next refill asks again. The pass then goes on as every pass
/// behind `late` does.
///
/// # Errors
///
/// `tried` returns the channel's error of a call, the error of an answer under another session than `session`
/// or that the pass does not go on past, the ledger's refusal of a row, and the errors of a covering ask. With
/// `taking` it returns as well the error of an ask that cannot be published, of an owner's record that is
/// refused, that answers the ask under another session or that no read finds inside the limit, the reason
/// [`late_completion::disagreeing`] names for the record it would take, and the failure of a line's write. It
/// notes the refill's answer in the tally ahead of that wait, so the tally of a pass that ends there counts
/// the refill.
fn tried(
    (call, book): (&mut dyn Call, &mut Book),
    (pattern, keys, session): (&Pattern, &[(u64, u64)], u64),
    tally: &mut Reused,
    late: bool,
    mut covering: Option<(At<'_>, &mut dyn FnMut() -> Option<u64>)>,
    mut taking: Option<Asking<'_>>,
) -> Result<(), String> {
    for &(key, version) in keys {
        tally.read += 1;
        tally.keys.push(key);
        let reply = call.call(asked(pattern, Op::Get, key, 0))?;
        sessioned(&reply, session)?;
        match reply.replied {
            Replied::Miss => {
                tally.missed.push(key);
                continue;
            }
            Replied::Hit {
                version: stated,
                bytes,
                judged_error: false,
                ..
            } if [0, version].contains(&stated) && pattern.intact(key, version, &bytes) => {
                tally.exact += 1;
            }
            Replied::Hit { .. } => {
                tally.other.push(key);
                return Ok(());
            }
            Replied::Error if late => {
                tally.unanswered.push(key);
                continue;
            }
            other => {
                return Err(format!(
                    "the owner answered {other:?} to the read of key {key}"
                ));
            }
        }
        // The ask of a pass that has taken no record yet stands ahead of the refill and waits for no answer.
        let number = match taking.as_mut() {
            Some((at, .., taken)) if taken.is_none() => Some(instants::ask(at.0, at.1, at.2)?),
            _ => None,
        };
        let replied = refill(call, book, pattern, (key, version), session)?;
        match &replied {
            Replied::Acked => {
                tally.acked = tally.acked.map(|acked| acked.saturating_add(1));
                tally.pass[1] = tally.pass[1].saturating_add(1);
            }
            Replied::Error | Replied::Refused if late => tally.unacked.push(key),
            replied => return Err(unacked_refill(key, replied)),
        }
        if let (Some(number), Some((at, clock, out, taken))) = (number, taking.as_mut()) {
            let (at, ordinal) = (*at, at.2);
            let limit_us = window(&mut **clock, at.1.limit_s)?;
            let record = answered(
                at,
                (number, session),
                (&mut **clock, limit_us),
                &mut std::thread::sleep,
            )?;
            let held = &record.outstanding;
            if (held.payload_writes, held.metadata_commands) != (0, 0) {
                if let Some(why) = late_completion::disagreeing(ordinal, &record) {
                    return Err(why);
                }
                tagged(out, "ASKED", instants::line(&record).trim_end())
                    .and_then(|()| tagged(out, "INSTANT", Instant::Late.word()))
                    .map_err(|error| format!("standard output: {:?}", error.kind()))?;
                **taken = Some(record);
            }
        }
        if replied != Replied::Acked {
            continue;
        }
        if let Some((at, clock)) = covering.as_mut() {
            let limit_us = window(&mut **clock, at.1.limit_s)?;
            let record = answer(
                *at,
                session,
                (&mut **clock, limit_us),
                &mut std::thread::sleep,
            )?;
            tally.covered = stated(record.reuse, tally)?;
            if tally.covered >= tally.ranges {
                return Ok(());
            }
        }
    }
    Ok(())
}

pub(crate) fn reuse_command(var: Var<'_>) -> i32 {
    if let Err(why) = Form::read(var) {
        return usage(&why);
    }
    // The late form's word, where it is set. An unset variable means no form. A text that is neither of the
    // two words ends the command with its usage, ahead of its connection. `killed` alone changes a `reuse`,
    // and that of a first tenure alone.
    let form = match late_completion::Form::given(var) {
        Ok(form) => form,
        Err(why) => return usage(&why),
    };
    let caller = (0, (own_euid(), &Host::system()));
    match stated_as(var, caller) {
        Ok(exercise) => {
            let (state, taking) = (StateDir::Of(0), (form, &mut Printed));
            reusing_with(&exercise, state, commands::remote, &mut clock_us, taking)
        }
        Err(why) => usage(&why),
    }
}

pub(crate) fn reuse_in(exercise: Exercise, state: StateDir) -> i32 {
    reusing(&exercise, state, commands::remote, &mut clock_us)
}

/// `reusing` runs `reuse` behind the cycle's last start and publishes `cell-reuse.<ordinal>`. It holds the same
/// state directory for its record reads, asks and publication, whatever the configured path names later. The
/// record lists the keys the pass read, in the
/// order it read them, beside its counts: `check` holds a reuse record to one pass over the filled keys of
/// the ledger's rows ahead of the record's first count by that list. The record states in
/// `pass` where the ledger stood around the pass: its count of rows as `reusing` read it under the ledger's
/// lock, and that count behind the last refill that the owner acknowledged. The pass holds that lock to its
/// end, so the rows between the two are its own, and `check` counts a refill's row between them alone.
///
/// `reuse` runs once behind one start, and one that ends ahead of its reservation spends no attempt
/// (ONE-ATTEMPT). At its
/// head, behind the read that names the last start and ahead of the ledger's opening, it exits 2 and changes
/// no entry where a reservation or a reuse record of that start stands ([`spent`]), whatever the record
/// names, a hit with other bytes among them, and whether it reads: no pass runs over a standing record. It
/// reserves its attempt with [`attempted`] under the ledger's lock that its first row is appended under,
/// behind its dial and its second look at the last start and right ahead of its first request. A pass that
/// ends ahead of that reservation, at a refusal, at a dial that fails or at a later start that stands, sent
/// nothing: it publishes no reuse record and exits as stated below, so the same start can be asked again. A
/// pass that ended between the reservation and its record leaves the reservation, and `check` reads it
/// ([`cut_short`]). `check` places a session's ledger rows against its
/// owner's count of acknowledged acts by position, so the rows of a second `reuse` behind a row that a kill cost
/// the first could be bound to the wrong keys, and the rule on a refill's rows reads one pass behind one start.
///
/// It asks the owner for the covered ranges only where the interrupted start's record is a hold's and names a
/// range, as [`Interrupted::ranges`] counts them; else it tries each key once, also behind an answer that names
/// a range, of which the recovery's owner adopts none. Behind a last start that was armed with `late` it goes
/// on past a read that the owner answers with an error and past a refill that it answers with no
/// acknowledgment under the open record's session, names those keys in its record and counts the refills the
/// owner acknowledged; neither answer is then a cause of an exit of 1. It exits 2 for a state directory it cannot
/// hold, for a refused input or record of the cycle and where a reservation or a reuse record of the last start stands: behind a serving owner also for an absent pattern
/// record, a ledger that cannot be opened, a ledger whose rows are not the pattern's acts and refills of them,
/// a ledger that holds a row under a session above the last open's, a ledger that holds a row under a
/// session that no accepted open of the cycle up to the last start names, as [`accepted_opens`] lists them and
/// [`unbound`] reads the rows, and a ledger that lacks an act of the pattern where the session of the last
/// start's open wrote an act of it, as [`unended`] reads the rows. It exits 0 once every recorded range is
/// covered, behind its one pass with none to cover, and behind a hit with other bytes, which it names and its
/// record holds for `check` to fail the cycle on. It exits 1 for what it could not judge: a last start whose
/// open was refused, whose owner has ended or whose end record is refused, each decided ahead of an absent
/// pattern record and the ledger, while a pattern record that stands and is refused exits 2 ahead of them; a
/// later start that stands where `reusing` reads the last start again, ahead of its dial and behind it, and
/// a dial that fails, each of which ends the command ahead of its reservation and with no reuse record;
/// a cycle with no ledger; a range that stays uncovered behind the pass; an owner that
/// refuses, answers a refill with no acknowledgment or answers under another session than the open record's;
/// an ask that cannot be published or that no record answers inside its limit; a clock that cannot be read; an
/// owner's record that is refused; an answer that [`stated`] refuses; or a channel, an append to the ledger or
/// a publication of the record that fails.
///
/// `reusing` is every `reuse` but one: [`reusing_with`], which holds the pass, takes the word of the late form
/// as well, and `reusing` hands it none.
pub(crate) fn reusing<C: Call>(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    reusing_with(exercise, state, connect, clock, (None, &mut Printed))
}

/// `reusing_with` is [`reusing`] with `form`, the word of the late form where the command was given one, and
/// `out`, the stream of its two lines. It is the `reuse` of a first tenure in the form `killed` only where
/// `form` is `killed`, the last start was armed with `late` and stands behind no interrupted start. For every
/// other `reuse`, the second tenure's behind the interrupted start among them, it writes nothing to `out`,
/// publishes no ask of its own and no settle record, and exits as [`reusing`] states.
///
/// A killed owner's writes are outstanding only while a client still sends them, so in that form the pass
/// itself asks for the owner's record and goes on refilling until the kill cuts it. [`tried`] takes the first
/// record that an ask around a refill finds with a payload write or a metadata command outstanding and prints
/// `ASKED` with it and `INSTANT late`, at which the exercise sends the kill. No command asks that owner behind
/// the taken ask: `check` reads the owner's last record, and a later answer would replace the one that the
/// settle record names. At the pass's end:
///
/// - Where a call of the pass ended with the channel's report of a channel that ended or broke, which is what
///   the kill leaves of a call, and a record was taken, `reusing_with` publishes its reuse record and then the
///   settle record through [`late_completion::stated`], with the form `killed` over the taken record, and
///   exits 0. The reuse record of that pass lists the cut key last and names it in no list.
/// - Where the pass ended whole behind a taken record, on another error, a call that ended at its limit among
///   them, or with no record taken, it publishes its reuse record and no settle record and exits 1: the kill
///   cut nothing that the command saw, and `check` reads the cycle as no result, since its start was armed
///   with `late` and no settle record states its form.
/// - Where the pass ended at a hit with other bytes it exits 0 with no settle record, as every `reuse` ends
///   there: `check` fails the cycle on the record's hit, ahead of its rule on the settle record.
///
/// It exits 1 as well where the settle record cannot be published, behind the publication of its reuse record.
/// Where the reuse record cannot be published it exits 1 and publishes no settle record: `check` reads only
/// the reuse records that stand, so a settle record beside none would state the form over a pass whose
/// observations no record holds.
pub(super) fn reusing_with<C: Call>(
    exercise: &Exercise,
    state: impl Into<StateDir>,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    (form, out): (Option<late_completion::Form>, &mut impl Write),
) -> i32 {
    let _said = super::super::cell::said::Deferred::begin();
    let input = [("WORKLOAD", exercise.workload.as_path())];
    let hold = state.into().held(&exercise.base.state, &input);
    let hold = match hold {
        Ok(hold) => hold,
        Err(why) => return usage(&why),
    };
    let mut pinned = exercise.clone();
    pinned.base.state = commands::pinned(&hold);
    let exercise = &pinned;
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let taken = outside_state(&base.state, &input).and_then(|()| {
        reserved(dir, "reuse", REUSE_RESERVE)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(exercise, &workload)?;
        // One attempt: a reservation or a reuse record of the last start ends the command at its head,
        // ahead of the ledger's opening, which can rewrite the ledger's tail.
        spent(dir, last)?;
        clean(dir, last, &opening, base)?;
        let (_, stands) = commands::patterned(exercise, &workload)?;
        let interrupted = Interrupted::read(dir, base, last)?;
        if let Some(interrupted) = &interrupted {
            interrupted.halved(exercise.keys)?;
        }
        let armed = Armed::read(dir, base, last)?;
        let late = armed.is_some_and(|armed| armed.instant == Instant::Late);
        Ok((pattern, (last, late), opening, interrupted, stands))
    });
    let (pattern, (last, late), opening, interrupted, stands) = match taken {
        Ok(taken) => taken,
        Err(why) => return usage(&why),
    };
    let session = match (opening.open, opening.session) {
        (Opened::Warm | Opened::Cold, Some(session)) => session,
        _ => return failed("the last start's open was refused"),
    };
    match end_status(dir, last, base) {
        Ok(None) => {}
        Ok(Some(status)) => {
            return failed(&format!(
                "the owner of start {last} has ended with status {status}"
            ));
        }
        Err(why) => return failed(&why),
    }
    let ledger = match stands {
        true => Book::open(dir, &exercise.header()),
        false => {
            Err("the cycle holds no pattern record: reuse refills what a fill wrote".to_owned())
        }
    };
    let ledger = ledger.and_then(|ledger| {
        if let Some((ledger, _)) = &ledger
            && !follows(&pattern, ledger)
        {
            return Err(
                "the ledger's rows are not the pattern's acts and refills of them".to_owned(),
            );
        }
        // Before connecting, reuse requires every ledger line's session to be at or below the opening session.
        if let Some((ledger, _)) = &ledger
            && let Some(line) = ledger.lines.iter().find(|line| line.session > session)
        {
            return Err(format!(
                "the ledger holds a row under session {}, above session {session} of start {last}'s open",
                line.session
            ));
        }
        // Each row's session is also an accepted open's: the sender labels a row with the session it connected
        // under, so a row under any other session is no row of a command of the cycle.
        if let Some((ledger, _)) = &ledger
            && let Some(why) = unbound(ledger, &accepted_opens(dir, base, last)?)
        {
            return Err(why);
        }
        // No refill is sent in the tenure of a fill that did not end whole.
        if let Some((ledger, _)) = &ledger
            && let Some(why) = unended(&pattern, ledger, session)
        {
            return Err(why);
        }
        Ok(ledger)
    });
    let ledger = match ledger {
        Ok(ledger) => ledger,
        Err(why) => return usage(&why),
    };
    let Some((ledger, mut book)) = ledger else {
        return failed("the cycle holds no ledger: reuse refills what a fill wrote");
    };
    // A pass over no filled key sends no request: it dials no owner, reserves nothing and publishes no reuse
    // record, and it ends below as a pass that read no key ends.
    let keys = filled(&ledger);
    let sends = !keys.is_empty();
    let mut tally = Reused {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: last,
        earlier: interrupted.as_ref().map(|interrupted| interrupted.ordinal),
        read: 0,
        keys: Vec::new(),
        exact: 0,
        other: Vec::new(),
        missed: Vec::new(),
        ranges: interrupted.as_ref().map_or(0, Interrupted::ranges),
        covered: 0,
        pass: [ledger.lines.len() as u64; 2],
        unanswered: Vec::new(),
        unacked: Vec::new(),
        acked: late.then_some(0),
    };
    let held = (interrupted.as_ref())
        .is_some_and(|interrupted| interrupted.instant().is_some_and(Instant::held));
    // The pass of a first tenure in the form `killed`, which takes the owner's record itself.
    let writer = form == Some(late_completion::Form::Killed) && late && interrupted.is_none();
    let mut took: Option<Record> = None;
    // The last start is read again ahead of the dial and behind it: a later start that stands at one of the two
    // reads ends the pass ahead of its first request; neither read tells a start that opens behind the second
    // one.
    let another = || match last_start(dir) {
        Ok(stands) if stands == last => Ok(()),
        Ok(_) => Err(format!(
            "another start than start {last} opened behind the read of its records"
        )),
        Err(error) => Err(format!("the state directory: {:?}", error.kind())),
    };
    let dialed = match sends {
        true => another()
            .and_then(|()| connect(exercise, &pattern, &opening))
            .map(Some),
        false => Ok(None),
    };
    // The attempt is reserved under the ledger's lock, behind the dial and the second look at the last start
    // and right ahead of the first request: a `reuse` that ends ahead of it spends nothing. `twice` holds the refusal of
    // an entry that took the reservation's name behind the command's first look. `unsent` is whether the
    // pass ended in an error with no request of it written whole, as its connection says.
    let (mut reserved, mut twice, mut unsent) = (false, None, false);
    let passed = dialed.and_then(|call| {
        let Some(call) = call else {
            return Ok(());
        };
        another()?;
        if let Err(why) = attempted(dir, base, last) {
            twice = Some(why.clone());
            return Err(why);
        }
        reserved = true;
        let at: At<'_> = (dir, base, last);
        let (covering, taking): (_, Option<Asking<'_>>) = match writer {
            true => (None, Some((at, &mut *clock, &mut *out, &mut took))),
            false => (
                (held && tally.ranges > 0).then_some((at, &mut *clock)),
                None,
            ),
        };
        let over = (&pattern, keys.as_slice(), session);
        let mut call = Written { call, whole: false };
        let passed = tried(
            (&mut call, &mut book),
            over,
            &mut tally,
            late,
            covering,
            taking,
        );
        unsent = passed.is_err() && !call.whole;
        passed
    });
    // A pass that ended ahead of its reservation sent no request. It publishes no reuse record, so the same
    // start can be asked again.
    if sends && !reserved {
        let why = passed.err().unwrap_or_default();
        return match twice {
            Some(why) => usage(&why),
            None => failed(&why),
        };
    }
    // A pass whose connection wrote no request whole read no key and left the owner no request to answer.
    // It takes its reservation away, under the ledger's lock that its book still holds, and publishes no
    // reuse record, so the same start can be asked again. A removal that fails leaves the reservation, which
    // `check` reads as a pass that left no record.
    if unsent {
        let name = record_name(ATTEMPT, last);
        let released =
            std::fs::remove_file(dir.join(&name)).and_then(|()| state::sync_directory(dir));
        let why = passed.err().unwrap_or_default();
        return match released {
            Ok(()) => failed(&format!(
                "{why}: the connection wrote no request of the pass, which leaves neither its \
                 reservation nor a reuse record"
            )),
            Err(error) => failed(&format!("{why}; {name}: {:?}", error.kind())),
        };
    }
    // The kill ends the channel, so the call that it cut ends with the channel's report of a channel that ended
    // or broke. A call that ended at its limit ended beside an owner that still held the channel.
    let cut = channel_ended;
    let name = record_name("reuse", last);
    let published = match sends {
        true => state::publish(dir, &name, instants::line(&tally).as_bytes()),
        false => Ok(()),
    };
    // The settle record stands only over a taken record, behind a cut and behind the reuse record. A fault
    // between the two publications then leaves a reuse record with no settle record. The missing settle
    // record keeps `check` from passing the cycle, and a hit that fails the cycle still reads `check:1` or
    // `check:2` ahead of it. No fault leaves a settle record that states the form `killed` beside no reuse
    // record.
    let form_stated = match (&published, &took, &passed) {
        (Ok(()), Some(record), Err(why)) if cut(why) => {
            late_completion::stated((dir, base, last), late_completion::Form::Killed, record)
        }
        _ => Ok(()),
    };
    drop(hold);
    if let Err(error) = published {
        return failed(&format!("{name}: {:?}", error.kind()));
    }
    if let Err(why) = form_stated {
        return failed(&why);
    }
    let number = took.as_ref().and_then(|record| record.ask).unwrap_or(0);
    match (passed, tally.other.first()) {
        (Err(why), _) if took.is_some() && cut(&why) => {
            told(format_args!(
                "{why}: a call of the pass behind ask {number} ended with an error of the channel, and the \
                 settle record states the form killed"
            ));
            0
        }
        (Err(why), _) => failed(&why),
        (Ok(()), Some(key)) => {
            told(format_args!(
                "the hit of key {key} holds other bytes than the pattern's at its last filled version"
            ));
            0
        }
        (Ok(()), None) if took.is_some() => failed(&format!(
            "the pass ended whole behind ask {number}: the kill cut no call of it, and the reuse states no form"
        )),
        (Ok(()), None) if writer => failed(
            "no record of the owner named a payload write or a metadata command outstanding behind a refill \
             of the pass: the reuse took none and states no form",
        ),
        (Ok(()), None) if held && tally.covered < tally.ranges => failed(&format!(
            "{} of {} recorded ranges are covered behind one refill of each key that hit",
            tally.covered, tally.ranges
        )),
        (Ok(()), None) => 0,
    }
}

/// The keys the standing check read, those of them whose first answer was a miss, the session of its first
/// reply, and whether the open it connected behind was refused, so that the owner it reads is an adopted one;
/// and, for a cycle behind `late` whose scan does not finish, or finishes behind a refused open, the keys whose
/// hit the owner's integrity check
/// refused or whose bytes are the pattern's at no version the pattern fills the key with, for each other hit
/// the version whose bytes it holds, each of the two under the session that the standing check holds its
/// answers to, which is the open record's behind an accepted open and none behind a refused one, and the key
/// of the
/// first read that ended with an error, a refusal or no reply, at which a standing scan ends. For the one
/// standing exit of 1 that is judged no further, the one behind a scan that finished, it holds what such a scan
/// shows: the count of the pattern's keys, once a connection was made, the keys that a request named and that
/// the standing check owes a read of, whether that check sent a refill, and whether no owner listened behind a
/// refused open, where that check makes no request.
#[derive(Default)]
pub(super) struct Reads {
    read: BTreeSet<u64>,
    pub(super) missed: BTreeSet<u64>,
    hit: BTreeSet<u64>,
    pub(super) session: Option<u64>,
    pub(super) adopted: bool,
    other: BTreeSet<u64>,
    versions: BTreeMap<u64, u64>,
    ended_at: Option<u64>,
    keys: Option<u64>,
    owed: BTreeSet<u64>,
    refill_sent: bool,
    silent: bool,
}

impl Reads {
    /// Whether the tap saw what a standing scan that finished shows: a connection, a read of each key of the
    /// pattern, and no key that a request named and that the standing check owes a read of. That check owes
    /// a read of a key behind a read of it that ended with no reply or with an answer it does not take, which
    /// is any but a hit or a miss under the session it pins, and behind a refill, which it follows with a read
    /// of the refilled key. Behind a refused open that no owner listens behind, the standing check makes no
    /// request, and its scan is finished as it begins. A scan that ended ahead of its first request, at a
    /// connection that failed among them, read no key, and is not one that finished.
    fn scanned(&self) -> bool {
        let whole = self.keys == Some(self.read.len() as u64);
        self.silent || (whole && self.owed.is_empty())
    }
}

/// `Tap` is the `Call` the standing check reads through. It hands each request to its connection and returns
/// the reply unchanged, and notes the key of each read whose first answer is a miss, the key of each hit with other
/// bytes that came under `pinned`, the version of each other hit that came under it,
/// the key of the first read that ended with no answer, and what a scan that finished shows
/// ([`Reads::scanned`]). `pinned` is the session the standing check holds each answer to a read to: the open
/// record's, and none behind a refused open, whether its record names a session or none. There that check
/// reads through the owner that still listens, whichever session its replies name, and the tap keeps each
/// hit as that check takes it: a hit with other bytes, and one at a version that the ledger superseded or
/// invalidated, is a read of the cycle's first invariant, and no state of the open record takes it from the
/// judgment.
/// `fills` holds, for each key, the versions the pattern fills it with: the ledger's rows name no other.
struct Tap<'n, C> {
    call: C,
    reads: &'n RefCell<Reads>,
    pattern: Pattern,
    pinned: Option<u64>,
    fills: BTreeMap<u64, Vec<u64>>,
}

impl<'n, C> Tap<'n, C> {
    fn over(call: C, reads: &'n RefCell<Reads>, (pattern, opening): (&Pattern, &Opening)) -> Self {
        let mut fills: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for act in pattern.steps().filter(|act| act.op == Op::Fill) {
            fills.entry(act.key).or_default().push(act.version);
        }
        reads.borrow_mut().keys = Some(pattern.keys);
        Self {
            call,
            reads,
            pattern: pattern.clone(),
            pinned: (opening.session).filter(|_| opening.open != Opened::Refused),
            fills,
        }
    }

    /// What the hit of `key` holds, for a reply that is a hit. `Err` is a hit with other bytes: the owner judged
    /// it an error, or its bytes are the pattern's at neither the version the reply states nor, for a reply that
    /// states version 0, one the pattern fills the key with. `Ok` is the version whose bytes the hit holds: the
    /// stated one or, for version 0, the one that [`resolved`] finds among the versions the pattern fills the
    /// key with, as the standing check resolves it. Whether the ledger issued that version, and no later one of
    /// the key, is [`unfinished`]'s to read. `None` is a reply that is no hit, and a hit whose bytes equal two
    /// versions, at which the standing check ends its scan with an error.
    fn held(&self, key: u64, replied: &Replied) -> Option<Result<u64, ()>> {
        let Replied::Hit {
            version,
            bytes,
            judged_error,
            ..
        } = replied
        else {
            return None;
        };
        if *judged_error {
            return Some(Err(()));
        }
        match *version {
            0 => {
                let fills = self.fills.get(&key).map_or(&[][..], Vec::as_slice);
                // `resolved` reads 0 for bytes that equal no version.
                match resolved(&self.pattern, fills, key, bytes).ok()? {
                    0 => Some(Err(())),
                    version => Some(Ok(version)),
                }
            }
            stated if self.pattern.intact(key, stated, bytes) => Some(Ok(stated)),
            _ => Some(Err(())),
        }
    }
}

impl<C: Call> Call for Tap<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let read = request.op == Op::Get;
        // The standing check sends a fill only as the refill of a key whose read missed.
        let refill = request.op == Op::Fill;
        let reply = match self.call.call(request) {
            Ok(reply) => reply,
            Err(why) => {
                let mut reads = self.reads.borrow_mut();
                if read {
                    reads.ended_at.get_or_insert(request.key);
                }
                reads.refill_sent |= refill;
                reads.owed.insert(request.key);
                return Err(why);
            }
        };
        let mut reads = self.reads.borrow_mut();
        reads.session.get_or_insert(reply.session);
        let first = read && reads.read.insert(request.key);
        if first && reply.replied == Replied::Miss {
            reads.missed.insert(request.key);
        }
        if first && matches!(reply.replied, Replied::Hit { .. }) {
            reads.hit.insert(request.key);
        }
        // A hit is kept where the standing check takes its answer: under the session it pins, and behind a
        // refused open, which pins none, under whichever session the reply names.
        let pinned = self.pinned.is_none_or(|session| session == reply.session);
        match self
            .held(request.key, &reply.replied)
            .filter(|_| read && pinned)
        {
            Some(Ok(version)) => {
                reads.versions.insert(request.key, version);
            }
            Some(Err(())) => {
                reads.other.insert(request.key);
            }
            None => {}
        }
        if read && matches!(reply.replied, Replied::Error | Replied::Refused) {
            reads.ended_at.get_or_insert(request.key);
        }
        reads.refill_sent |= refill;
        // The standing check takes a hit or a miss in answer to a read, under the session it pins. It owes a
        // read of the key behind every other answer, at which its scan ends, and behind a refill, which it
        // follows with a read of the refilled key.
        let taken = read && pinned && matches!(reply.replied, Replied::Hit { .. } | Replied::Miss);
        match taken {
            true => reads.owed.remove(&request.key),
            false => reads.owed.insert(request.key),
        };
        Ok(reply)
    }
}

/// The keys that a reuse record credits: the exact hits whose refill the owner acknowledged. They are the first
/// keys of the record's list, as many as it counts refills acknowledged, that it names neither missed nor
/// unanswered nor left with no acknowledgment. A pass that ended at the error of a read or of a refill lists
/// that key last and names it in no list, and a pass that ended at a hit with other bytes lists that key last,
/// so the key is none of them. A record that counts no refill credits no key. [`unfilled`] holds the count of
/// acknowledged refills to the ledger's rows of these keys, and [`ruled`] fails a late cycle whose standing
/// check missed one of them.
fn credited(reused: &Reused) -> BTreeSet<u64> {
    exact(reused, reused.acked.unwrap_or(0))
}

/// The first `count` keys of a reuse record's list that it names neither missed nor unanswered nor left with no
/// acknowledgment: the exact hits, in the order of the pass, whose refill the record names in no list. The
/// key that ended a pass, at a read's error or at a hit with other bytes, stands last in the list, behind
/// each of them.
fn exact(reused: &Reused, count: u64) -> BTreeSet<u64> {
    let aside = [&reused.missed, &reused.unanswered, &reused.unacked];
    let credited = (reused.keys.iter()).filter(|key| aside.iter().all(|keys| !keys.contains(key)));
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    credited.take(count).copied().collect()
}

/// The keys of `credited` whose refill by the pass of `reused` the ledger holds: a fill of the
/// key at its version, under the session of the record's own start, the session that `opens`, the accepted
/// opens of the cycle, names for the start of `reused`, and among the rows that the record's `pass` bounds:
/// from the ledger's count of rows when the pass began up to its count behind the pass's last acknowledged
/// refill. A row of that session outside those bounds is another command's, a `check` that refilled a key
/// or a fill's stream, and backs no refill of the pass. [`refill`] appends a fill's row under the session of
/// its start's open behind each acknowledgment, ahead of the tally's count of it, at the version of the key's
/// last fill row, so the ledger holds such a row for each refill that a pass had acknowledged. A row counts
/// only where the key's row ahead of it is a fill at the same version: a fill at another version, and a
/// key's first fill, is no refill of a pass. A fill under another session, the interrupted start's among
/// them, is no row of a refill of this pass, and a fill of another key stands in for no credited key's row.
///
/// One pass refills a key once. Where one credited key holds two such rows inside the record's span, no one
/// pass wrote them, and the ledger does not tell which of the two is the record's pass's: no key of the
/// record counts, also one that holds a single row.
///
/// The rule rests on one `reuse` behind one start, which the reservation of [`attempted`] holds, and on the
/// record's `pass`: `reuse` holds the ledger's lock from its first count to its last row, so no other
/// command's row stands inside the span, and a row of the same session outside it, the row of a `check` that
/// refilled a key or of a fill's stream, is not read as the pass's. Two such rows of one key inside the span
/// are rows that no one pass wrote, and no key of the record counts. [`judged`] still hands [`ruled`] the
/// ledger as it stood ahead of the rows of the check that it judges. The span is held to its own order,
/// the first count at or below the second ([`written`]), and to nothing else of the ledger: a record that
/// states a wider span than its pass counts rows of its session inside that span.
///
/// [`unfilled`] and [`earned`] read the count of these keys, and [`ruled`] charges the miss of
/// a credited key only where the key is one of them.
fn backed(
    reused: &Reused,
    credited: &BTreeSet<u64>,
    ledger: &Ledger,
    opens: &[(u64, u64)],
) -> BTreeSet<u64> {
    let start = reused.ordinal;
    let session =
        (opens.iter()).find_map(|&(ordinal, session)| (ordinal == start).then_some(session));
    let [began, ended] = reused.pass;
    let mut last: BTreeMap<u64, (Op, u64)> = BTreeMap::new();
    let mut held: BTreeMap<u64, u64> = BTreeMap::new();
    for (at, line) in (0..).zip(&ledger.lines) {
        let refill = last.get(&line.key) == Some(&(Op::Fill, line.version));
        let own = line.op == Op::Fill && Some(line.session) == session;
        let inside = (began..ended).contains(&at);
        if refill && own && inside && credited.contains(&line.key) {
            *held.entry(line.key).or_default() += 1;
        }
        last.insert(line.key, (line.op, line.version));
    }
    match held.values().any(|rows| *rows > 1) {
        true => BTreeSet::new(),
        false => held.into_keys().collect(),
    }
}

/// The count of ranges that `reused` states covered, where the ledger holds the refills that earned it, and 0
/// where it does not. [`tried`] takes a coverage answer only behind an acknowledged refill, whose row
/// [`refill`] has appended by then, so a record with a range covered that a pass wrote has a fill of a key it
/// credits as an exact hit under the session of its own start, as [`backed`] counts those rows. With no such
/// row the record's coverage is one that no pass obtained beside that ledger, and counts as 0. A record that
/// states every range covered is of a pass that ended right behind an acknowledged refill, so each of its
/// exact hits holds such a row, and with one short it counts as 0 too. A pass that ended on a failed refill
/// behind a part of its ranges holds one exact hit more than it has rows: that record keeps its count. The
/// keys are those whose refill the record counts as acknowledged, as [`credited`] reads them, and for a record
/// that counts none, of a start that was not armed with `late`, each of its exact hits. A key that the record
/// names under `unacked` needs no row and takes no credit: its refill left none, so the count of rows asked
/// and the count of refills credited are one number. The rule is a lower
/// bound: the rows name no extent, so it does not show that a refill covered the extent of a recorded range.
fn earned(reused: &Reused, ledger: &Ledger, opens: &[(u64, u64)]) -> u64 {
    if reused.covered == 0 {
        return 0;
    }
    let credited = exact(reused, reused.acked.unwrap_or(reused.exact));
    let needed = match reused.covered >= reused.ranges {
        true => (credited.len() as u64).max(1),
        false => 1,
    };
    match backed(reused, &credited, ledger, opens).len() as u64 >= needed {
        true => reused.covered,
        false => 0,
    }
}

/// `unfilled` names a cycle behind `late` no result where its last `reuse` had no refill acknowledged: no refill
/// of such a cycle is known to have filled over the space the late or the held writes name. It is a rule of the
/// event: [`ruled`] asks it last, only where no judgment of the cycle fails. A refill that the
/// owner answered with an error may have been published or not, and the record counts it with the refused ones.
/// `unfilled` names the cycle so as well where no `reuse` ran behind the last start, and where one ran that
/// counted no refill because that start was not armed with `late`. A `reuse` that ended at a hit with other
/// bytes is judged, whatever it refilled. One acknowledged refill is a lower bound: the count names no extent,
/// so it does not show that a refill covered the extent of a write the interrupted tenure held.
///
/// The record's count is held to `ledger`, as [`backed`] counts the fills of the keys that [`credited`] reads
/// from the record under the session that `opens` names for the record's start, the judged one. Where fewer
/// of the credited keys hold a fill under that session than the
/// record counts refills acknowledged, the count is one that no `reuse` wrote beside that ledger, and the
/// cycle is no result. The bound is a lower one here too: the rows name no extent.
fn unfilled(reused: Option<&Reused>, ledger: &Ledger, opens: &[(u64, u64)]) -> Option<String> {
    let Some(reused) = reused else {
        return Some("no reuse ran behind the cycle's last start".to_owned());
    };
    if !reused.other.is_empty() {
        return None;
    }
    let acked = match reused.acked {
        Some(0) => return Some("the cycle's last reuse had no refill acknowledged".to_owned()),
        Some(acked) => acked,
        None => {
            let why = "the cycle's last reuse counted no refill: its start was not armed with late";
            return Some(why.to_owned());
        }
    };
    let start = reused.ordinal;
    let held = backed(reused, &credited(reused), ledger, opens).len() as u64;
    (held < acked).then(|| {
        format!(
            "the cycle's last reuse counts {acked} refills acknowledged, and the ledger holds a fill of {held} \
             of those keys under the session of start {start}"
        )
    })
}

/// The reason a cycle is no result where the start `start` was armed with `instant` and its owner left no
/// record.
fn recordless(start: u64, instant: Instant) -> String {
    let word = instant.word();
    format!("start {start} was armed with {word} and its owner left no record")
}

/// For an interrupted start armed with `late`, `unrecorded` reports the reason for a missing cycle judgment:
/// either that start's owner left no
/// record or [`late_completion::unstated`] supplies the reason. It returns `None` for a start that was armed with another
/// instant or with none: for such a cycle [`ruled`] asks [`unreached`] for the instant's precondition among its
/// rules on the records, and holds the two counts of missed fills and the judgments apart from it.
fn unrecorded(interrupted: &Interrupted) -> Option<String> {
    if interrupted.instant() != Some(Instant::Late) {
        return None;
    }
    let start = interrupted.ordinal;
    let Some(record) = &interrupted.record else {
        return Some(recordless(start, Instant::Late));
    };
    late_completion::unstated(start, record, interrupted.settled.as_ref())
}

/// `written` holds a reuse record's counts to those a `reuse` writes. [`tried`] counts a key as read ahead of its
/// answer and then as a miss or as a hit with exact bytes, ends at the first hit with other bytes, which it
/// counts in neither, and takes the owner's count of covered ranges only behind a refill, which follows a hit
/// with exact bytes. So the record names at most one key with other bytes; its count of keys read is the misses
/// and the exact hits and one more beside such a key; with no such key it is that sum, or one more where the
/// reuse ended on a read's own error; and it states a range covered only beside an exact hit. A pass with ranges
/// to cover ends at the refill behind which the owner states the last of them covered, so it meets no hit with
/// other bytes and no read's error behind that refill, and a pass that ended at either had a range left: a
/// record that states every one of a positive count of ranges covered names no key with other bytes and counts
/// no read beyond its exact hits and misses.
///
/// `written` holds the record's list of keys read to one pass as well. A pass reads each key once, so the list
/// holds as many keys as the record counts read and none twice; each key that missed and the key with other
/// bytes is a key of the list, and none is both; the misses stand in the order of the keys read; and the pass
/// ends at the hit with other bytes, so that key is
/// the last of the list. A miss ends no pass, which reads on behind it: a pass that ended at the refill that
/// covers its last range, or at a read that ended on its own error, lists that key last, and the key is no
/// miss. `filled` holds the filled keys that the record's pass could read, as [`domain_ahead`] reads them
/// from the rows of the cycle's ledger ahead of the record's first count, where
/// the caller holds that ledger: a pass reads those keys alone, so each key of the list is one of them, and a
/// list whose last key is a miss holds every one of them. A row behind that count, a later fill or a later
/// invalidation, changes nothing of what the pass could read, so one rule holds the record's keys at its
/// admission and at the charge of its misses, for the record of the judged start and for one below it. A
/// caller that holds no ledger hands `None`, and the record is then held to its own list alone.
///
/// A `reuse` behind a start that was armed with `late` counts the refills the owner acknowledged in `acked`, and
/// it alone goes on past a read that the owner answered with an error, which it names in `unanswered` and
/// counts as a key read that is neither a hit nor a miss, and past a refill answered with no acknowledgment,
/// which it names in `unacked`. So for a record that holds `acked` the count of keys read is the exact hits,
/// the misses and the unanswered reads, or one more beside a key with other bytes or a read's own error; and a
/// record that holds no `acked` names no unanswered read and no unacknowledged refill. For a record whose three
/// late members read nothing the sums are those of the paragraph above. A pass notes a key under `unanswered`
/// at its read and under `unacked` at its refill, which follows an exact hit, so each key of those two lists
/// is a key of the record's list as well, and no key stands twice in the four lists of misses, of the hit with
/// other bytes, of unanswered reads and of unacknowledged refills: [`credited`] reads the credited keys from
/// those names.
///
/// Each hit with exact bytes takes one refill, which the owner acknowledges or leaves with no acknowledgment.
/// So for a record that holds `acked`, that count and the keys of `unacked` number the exact hits. They number
/// one fewer only where the pass ended at a refill's own error, behind its last exact hit: such a record names
/// no key with other bytes, counts no key read beyond its exact hits, misses and unanswered reads, and does
/// not state every one of a positive count of ranges covered. The sum is a consistency of the tally: it names
/// no extent that a refill covered. A pass takes the owner's count of covered ranges only behind a refill that
/// the owner acknowledged, so such a record states a range covered only beside an acknowledged refill.
///
/// # Errors
///
/// `written` returns an error that states the counts for a record outside those, a sum that passes `u64`
/// included, and for a list of another length than the count of keys read, and an error that names the key
/// for every other list outside one pass.
fn written(reused: &Reused, filled: Option<&BTreeSet<u64>>) -> Result<(), String> {
    let (exact, missed, other) = (reused.exact, reused.missed.len(), reused.other.len());
    let (unanswered, unacked) = (reused.unanswered.len(), reused.unacked.len());
    let [began, ended] = reused.pass;
    if began > ended {
        return Err(format!(
            "the reuse record states a pass that began at {began} rows of the ledger and ended its refills \
             at {ended}, which no reuse writes"
        ));
    }
    if reused.acked.is_none() && (unanswered > 0 || unacked > 0) {
        return Err(format!(
            "the reuse record names {unanswered} reads left unanswered and {unacked} refills left \
             unacknowledged and counts no acknowledged refill, which no reuse writes: its start was not \
             armed with late"
        ));
    }
    let judged = exact
        .checked_add(missed as u64)
        .and_then(|judged| judged.checked_add(unanswered as u64));
    let ended = judged.and_then(|judged| judged.checked_add(1));
    let counted = match other {
        0 => judged == Some(reused.read) || ended == Some(reused.read),
        1 => ended == Some(reused.read),
        _ => false,
    };
    if !counted {
        return Err(format!(
            "the reuse record counts {} keys read beside {exact} hits with exact bytes, {missed} misses and \
             {other} hits with other bytes, which no reuse writes",
            reused.read
        ));
    }
    if reused.covered > 0 && exact == 0 {
        return Err(format!(
            "the reuse record states {} ranges covered behind no hit with exact bytes, which no reuse writes",
            reused.covered
        ));
    }
    let whole = reused.ranges > 0 && reused.covered >= reused.ranges;
    if whole && (other > 0 || judged != Some(reused.read)) {
        return Err(format!(
            "the reuse record states each of its {} ranges covered beside {other} hits with other bytes and \
             {} keys read over {exact} hits with exact bytes and {missed} misses, which no reuse writes: a \
             pass ends at the refill that covers its last range",
            reused.ranges, reused.read
        ));
    }
    let mut listed = BTreeSet::new();
    if let Some(key) = reused.keys.iter().find(|key| !listed.insert(**key)) {
        return Err(format!(
            "the reuse record lists key {key} as read twice, which no reuse writes: a pass reads each key once"
        ));
    }
    if listed.len() as u64 != reused.read {
        return Err(format!(
            "the reuse record lists {} keys read and counts {}, which no reuse writes",
            listed.len(),
            reused.read
        ));
    }
    let outside = filled.and_then(|filled| listed.difference(filled).next());
    if let Some(key) = outside {
        return Err(format!(
            "the reuse record lists key {key} as read, which no reuse writes: the key is no filled key of the \
             ledger"
        ));
    }
    // A pass notes a key in one place at most: as a miss, as the hit with other bytes, as a read left
    // unanswered or as a refill left with no acknowledgment.
    let mut named = BTreeSet::new();
    let lists = [
        &reused.missed,
        &reused.other,
        &reused.unanswered,
        &reused.unacked,
    ];
    let unread =
        (lists.into_iter().flatten()).find(|key| !listed.contains(key) || !named.insert(**key));
    if let Some(key) = unread {
        return Err(format!(
            "the reuse record names key {key} as missed, as hit with other bytes, as left unanswered or as \
             left unacknowledged outside its one read of that key, which no reuse writes"
        ));
    }
    // A pass notes a miss at its read, so the misses stand in the order of the keys read.
    let mut reads = reused.keys.iter();
    let unordered = (reused.missed.iter()).find(|key| !reads.any(|read| read == *key));
    if let Some(key) = unordered {
        return Err(format!(
            "the reuse record names the miss of key {key} out of the order of its reads, which no reuse \
             writes"
        ));
    }
    let last = reused.other.first();
    if let Some(key) = last.filter(|key| reused.keys.last() != Some(key)) {
        return Err(format!(
            "the reuse record lists a read behind the hit of key {key} with other bytes, which no reuse \
             writes: a pass ends at that hit"
        ));
    }
    // The pass reads on behind a miss, so the key it lists last is a miss only where it read every key it had.
    let erred = other == 0 && ended == Some(reused.read);
    let trailing = (reused.keys.last()).filter(|key| reused.missed.contains(key));
    if let Some(key) = trailing.filter(|_| whole || erred) {
        return Err(format!(
            "the reuse record lists the miss of key {key} as its last read, which no reuse writes: a pass \
             that covered its last range ends at that refill, and one that counts a read beyond its hits \
             and misses ends at that read"
        ));
    }
    let left = filled.map_or(0, |filled| filled.len().saturating_sub(listed.len()));
    if let Some(key) = trailing.filter(|_| left > 0) {
        return Err(format!(
            "the reuse record lists the miss of key {key} as its last read and leaves {left} filled keys \
             of the ledger unread, which no reuse writes: a pass reads on behind a miss"
        ));
    }
    if let Some(acked) = reused.acked {
        let refilled = acked.checked_add(unacked as u64);
        let ended_at_a_refill = other == 0
            && judged == Some(reused.read)
            && !whole
            && refilled.and_then(|refilled| refilled.checked_add(1)) == Some(exact);
        if refilled != Some(exact) && !ended_at_a_refill {
            return Err(format!(
                "the reuse record counts {acked} refills acknowledged and {unacked} left unacknowledged \
                 beside {exact} hits with exact bytes, which no reuse writes"
            ));
        }
        if reused.covered > 0 && acked == 0 {
            return Err(format!(
                "the reuse record states {} ranges covered beside no refill acknowledged, which no reuse \
                 writes",
                reused.covered
            ));
        }
    }
    Ok(())
}

/// `admitted` accepts `None` and returns `Ok(reused)` on success. `filled` holds the filled keys of the cycle's
/// ledger where the caller holds that ledger, as [`written`] takes them.
///
/// # Errors
///
/// `admitted` returns an error if `reused.earlier != Some(interrupted.ordinal)`,
/// `reused.ranges != interrupted.ranges()`, or `reused.covered > reused.ranges`, and [`written`]'s error for
/// counts and a list of keys that no `reuse` writes.
pub(super) fn admitted<'r>(
    interrupted: &Interrupted,
    reused: Option<&'r Reused>,
    filled: Option<&BTreeSet<u64>>,
) -> Result<Option<&'r Reused>, String> {
    let Some(reused) = reused else {
        return Ok(None);
    };
    let start = interrupted.ordinal;
    if reused.earlier != Some(start) {
        return Err(format!(
            "the reuse record names start {:?} as the interrupted one, and that start is start {start}",
            reused.earlier
        ));
    }
    if reused.ranges != interrupted.ranges() {
        return Err(format!(
            "the reuse record counts {} ranges, and the record of start {start} names {}",
            reused.ranges,
            interrupted.ranges()
        ));
    }
    if reused.covered > reused.ranges {
        return Err(format!(
            "the reuse record states {} of {} ranges covered",
            reused.covered, reused.ranges
        ));
    }
    written(reused, filled)?;
    Ok(Some(reused))
}

/// The shape of a cycle's stream: the count of the pattern's acts, behind which the stream's refills follow in
/// the ledger, the count of keys that one round of the stream refills, and the count of the pattern's acts that
/// stand in the ledger, as its first rows and in the pattern's order.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stream {
    pub(super) acts: u64,
    pub(super) refilled: u64,
    pub(super) written: u64,
}

/// `unreached` names why a cycle behind `interrupted` is no result, where it is none: the start was armed with an
/// instant and its owner left no record; the instant is a held one and the record names another word or 0
/// device operations of the instant's kind; the instant is `streaming` and the record does not read asked with
/// an ask's number, a number that is not held to the fill's own ask; the reuse
/// record covers fewer ranges than the record names and names no hit with other bytes, at which
/// a reuse ends, where the record's coverage counts as [`earned`] reads it against the ledger's fills under
/// the session that `opens` names for the record's own start, so a coverage that no refill row of that
/// session backs counts as none; or the instant is `streaming` and the interrupted session's rows behind the
/// stream's `acts`
/// number the stream's rounds times its `refilled` keys, so the kill interrupted no refill. Behind `late` the
/// reasons are those of [`late_completion::unreached`]: the ones [`unrecorded`] names, and behind them the precondition of
/// the cycle's form. [`ruled`] places them in the order of its late branch, with the rule on the cycle's last
/// `reuse`, [`unfilled`]. A start whose owner's record holds the counts that only a start with `late` has its
/// owner keep, and which left no armed record or one of another instant, is no result either: the cycle's
/// records do not agree on what it was armed with.
pub(super) fn unreached(
    interrupted: &Interrupted,
    reused: Option<&Reused>,
    Stream { acts, refilled, .. }: Stream,
    ledger: &Ledger,
    opens: &[(u64, u64)],
) -> Option<String> {
    let start = interrupted.ordinal;
    let Some(instant) = interrupted.instant() else {
        let kept = (interrupted.record.as_ref()).is_some_and(|record| record.late.is_some());
        return kept.then(|| {
            format!("start {start} left no armed record, and its owner kept the counts of late")
        });
    };
    if instant.point().is_some() {
        return None;
    }
    let Some(record) = &interrupted.record else {
        return Some(recordless(start, instant));
    };
    let word = instant.word();
    if instant == Instant::Late {
        return late_completion::unreached(start, record, interrupted.settled.as_ref());
    }
    if record.late.is_some() {
        return Some(format!(
            "start {start} was armed with {word}, and its owner kept the counts of late"
        ));
    }
    if instant.held() && record.instant != word {
        return Some(format!(
            "the owner of start {start} held at no instant: its record reads {}",
            record.instant
        ));
    }
    if !instant.held() && (record.instant != instants::ASKED || record.ask.is_none()) {
        return Some(format!(
            "the record of start {start} is no answer to an ask with its number: it reads {}",
            record.instant
        ));
    }
    if record.outstanding.of_kind(instant) == Some(0) {
        return Some(format!(
            "the record of start {start} names 0 device operations outstanding at {word}"
        ));
    }
    let ranges = interrupted.ranges();
    // Only reuse records that `admitted` accepts can contribute coverage or a hit with other bytes. The
    // admission holds the record to the keys that its pass could read, those of the rows ahead of its own
    // first count.
    let filled = domain_ahead(ledger, reused.map_or(0, |reused| reused.pass[0]));
    let reused = admitted(interrupted, reused, Some(&filled)).ok().flatten();
    let covered = reused.map_or(0, |reused| earned(reused, ledger, opens));
    let other = reused.is_some_and(|reused| !reused.other.is_empty());
    if instant.held() && covered < ranges && !other {
        return Some(format!(
            "the reuse covers {covered} of the {ranges} ranges that start {start} recorded"
        ));
    }
    let session = |line: &&Line| Some(line.session) == interrupted.session;
    let rows = ledger.lines.iter().filter(session).count() as u64;
    let rounds = (interrupted.armed.as_ref()).and_then(|armed| armed.rounds);
    let refills = rounds.unwrap_or(0).saturating_mul(refilled);
    let sent = instant == Instant::Streaming && rows >= acts.saturating_add(refills);
    sent.then(|| {
        format!("the ledger holds the stream's last act: the kill of start {start} cut no refill")
    })
}

/// `misses` judges the filled keys among `missed`, the keys whose last ledger row is a fill: it returns the count
/// of those whose miss fails the cycle and the count of those whose miss passes.
///
/// `sessions` names each session of the cycle whose rows bind a recovery, with the count of its first rows that
/// bind as fills: an interrupted session with its `owed`, and a session whose tenure ended in a clean stop with
/// `u64::MAX`, every row. A row of such a session binds a recovery where it is a fill among that many first rows
/// of its session, or an invalidation at any place: the journal's persisted prefix bounds what a recovery owes
/// of an interrupted session's fill, a clean stop settles every act that its owner acknowledged, and the store
/// holds an acknowledged invalidation. The rows bind in the ledger's order. A miss fails where the key's last
/// binding row is a fill, in whichever of those sessions it lies. It passes where that row is an invalidation
/// and where the key has no binding row.
///
/// `flight` names the first act of the pattern that has no ledger row, where that act is an invalidation and
/// [`in_flight`] does not rule it out: the count of the pattern's rows in the ledger, and the key. The rule
/// proves neither that the fill sent it nor that the owner took it; the owner may have applied it, or may have
/// acknowledged it with its row lost to the kill, so it binds as an invalidation behind those rows. It excuses
/// a miss of its key and forbids no hit.
pub(super) fn misses(
    ledger: &Ledger,
    sessions: &[(u64, u64)],
    missed: &BTreeSet<u64>,
    flight: Option<(usize, u64)>,
) -> (u64, u64) {
    let mut seen: BTreeMap<u64, u64> = BTreeMap::new();
    let mut binding: Vec<(Op, u64)> = Vec::new();
    for (index, line) in ledger.lines.iter().enumerate() {
        if let Some((_, key)) = flight.filter(|(rows, _)| *rows == index) {
            binding.push((Op::Invalidate, key));
        }
        let Some((_, owed)) = sessions
            .iter()
            .find(|(session, _)| *session == line.session)
        else {
            continue;
        };
        let at = seen.entry(line.session).or_insert(0);
        if line.op == Op::Invalidate || *at < *owed {
            binding.push((line.op, line.key));
        }
        *at += 1;
    }
    if let Some((_, key)) = flight.filter(|(rows, _)| *rows >= ledger.lines.len()) {
        binding.push((Op::Invalidate, key));
    }
    let (mut failing, mut passing) = (0, 0);
    for (key, _) in filled(ledger) {
        if !missed.contains(&key) {
            continue;
        }
        match binding.iter().rev().find(|(_, bound)| *bound == key) {
            Some((Op::Fill, _)) => failing += 1,
            _ => passing += 1,
        }
    }
    (failing, passing)
}

/// `late_marked` names the first mark of `late` that a start of the cycle at or below `last` holds: an armed
/// record that names `late`, or an owner's record that keeps the counts of `late`. [`judged`] asks it for a
/// last start that stands behind no interrupted start and was given no instant: such a cycle is graded by no
/// rule of the late completion, so a mark of `late` in it is evidence that does not agree, and the cycle is no
/// result. It reads no settle record: `settle` refuses a start that was not armed with `late`, and behind such
/// a start no command reads one.
///
/// It lists the armed records and the owner's records of the directory and reads those at or below `last`, by
/// rising ordinal, so the first mark it names is the lowest start's and its cost follows the directory's
/// entries, whatever the ordinal of the last start.
///
/// # Errors
///
/// `late_marked` returns the failure of either listing, the refusal of a record it reads, and an error for a
/// record that a listing named and that is absent at its read: the mark of such a start is unread.
pub(super) fn late_marked(dir: &Path, base: &Base, last: u64) -> Result<Option<String>, String> {
    let listed = |kind: &str| {
        let unlisted = |error: std::io::Error| format!("the {kind} records: {:?}", error.kind());
        let found = ordinals(dir, kind).map_err(unlisted)?;
        let below = found.into_iter().filter(|start| *start <= last);
        Ok::<BTreeSet<u64>, String>(below.collect())
    };
    let (arms, records) = (listed("armed")?, listed("instant")?);
    let left = |kind: &str, start: u64| {
        format!(
            "{} left its name behind the listing of the {kind} records",
            record_name(kind, start)
        )
    };
    for &start in arms.union(&records) {
        let armed = Armed::read(dir, base, start)?;
        let record = Record::read(dir, base, start)?;
        if armed.is_none() && arms.contains(&start) {
            return Err(left("armed", start));
        }
        if record.is_none() && records.contains(&start) {
            return Err(left("instant", start));
        }
        let mark = if armed.is_some_and(|armed| armed.instant == Instant::Late) {
            "was armed with late"
        } else if record.is_some_and(|record| record.late.is_some()) {
            "has an owner's record that keeps the counts of late"
        } else {
            continue;
        };
        return Ok(Some(format!(
            "start {start} {mark}, and start {last} stands behind no interrupted start"
        )));
    }
    Ok(None)
}

/// Whether start `last` stands behind a start that was armed with `late`: the latest earlier start with an
/// accepted open, as [`instants::earlier`] finds it, whose end record reads no clean stop, by its armed record
/// alone. It reads no owner's record of that start and no other record of the start history than the open
/// records, that start's end record and its armed record, so a refusal of a record outside those does not
/// reach it. A refusal of one of those is returned and is no answer: its caller then knows of no `late` to
/// hold a hit by, and decides what the refusal hides.
///
/// # Errors
///
/// `behind_late` returns the refusal of a record it reads.
fn behind_late(dir: &Path, base: &Base, last: u64) -> Result<bool, String> {
    match instants::earlier(dir, base, last)? {
        Some((earlier, _)) if end_status(dir, earlier, base)? != Some(0) => {
            let armed = Armed::read(dir, base, earlier)?;
            Ok(armed.is_some_and(|armed| armed.instant == Instant::Late))
        }
        _ => Ok(false),
    }
}

/// The hits that `tapped` kept of a standing scan and that fail the standing check's first two rules against
/// `ledger`: the keys of the hits with other bytes, and the keys of the hits at an invalidated version. Rule 1:
/// the ledger holds a fill of the key at the hit's version, or lacks that fill as the first act of the pattern
/// it does not hold, and holds no later fill of the key; a hit that fails it, the intact bytes of a version
/// that a later fill superseded among them, is a hit with other bytes, as one that the tap kept with no
/// version is. Rule 2, by the standing check's own predicate: the ledger's last invalidation of the key does
/// not cover the version. Behind a peer the standing rule on a hit's bytes also credits a version that the
/// former's ledger issued, which is not read here: `lone` is false for such an exercise, and no hit of its
/// cycle is held to rule 1. [`unfinished`] reads the hits of a scan that did not finish so, and [`judged`]
/// those of a scan that finished behind a refused open.
fn misserved(
    tapped: &Reads,
    pattern: &Pattern,
    ledger: &Ledger,
    lone: bool,
) -> (BTreeSet<u64>, Vec<u64>) {
    let next = unwritten(pattern, ledger);
    let superseded = |key: u64, version: u64| {
        let filled = |line: &&Line| line.key == key && line.op == Op::Fill;
        let fills = || ledger.lines.iter().filter(filled);
        let last = fills().next_back().map_or(0, |line| line.version);
        let owed = Act {
            op: Op::Fill,
            key,
            version,
        };
        let issued = fills().any(|line| line.version == version) || next == Some(owed);
        !(issued && version >= last)
    };
    let invalidated = |key: u64, version: u64| {
        let own: Vec<&Line> = ledger.lines.iter().filter(|line| line.key == key).collect();
        invalidation_covers(&own, version)
    };
    let hits = || {
        tapped
            .versions
            .iter()
            .map(|(&key, &version)| (key, version))
    };
    let first = hits().filter(|&(key, version)| lone && superseded(key, version));
    let second = hits().filter(|&(key, version)| invalidated(key, version));
    let mut other = tapped.other.clone();
    other.extend(first.map(|(key, _)| key));
    (other, second.map(|(key, _)| key).collect())
}

/// `unfinished` judges a cycle behind `late` whose standing check ended ahead of its report, whatever end it
/// took, a read with no answer and a refill of its own with no acknowledgment among them, so
/// that it exited 1, printed no `RESULT` and wrote no report: a hit with other bytes that was read ahead of
/// that end fails the cycle, as the first
/// point of the late order of [`ruled`] has it. `tapped` holds the keys of such hits that the standing check
/// read through its [`Tap`], the version of each other hit it read, each under the session that the standing
/// check held its answers to, which is none behind a refused open, and the
/// key of the read its scan ended at. `unfinished` holds each of those other hits to the standing check's
/// rule on a hit's bytes, as [`misserved`] reads both rules, against the ledger as it reopens it in the pinned
/// directory, once, under the ledger's
/// lock, which it holds through its reads and its one publication: the ledger holds a fill
/// of the key at the hit's version, or lacks that fill as the first act of the pattern it does not hold, and it
/// holds no later fill of the key. A hit that fails it, the intact bytes of a version that a later fill
/// superseded among them, is a hit with other bytes. For an exercise with a peer the standing rule also
/// credits a version that the former owner's ledger issued, and `unfinished` holds no hit of such a cycle to
/// that rule. It holds each of those hits to the standing check's rule on an invalidated key as well, by that
/// check's own predicate: a hit at a version that the ledger's last invalidation of its key covers is a served
/// removal, and it fails the cycle with `check:2` where no hit fails the rule on a hit's bytes. A ledger that
/// cannot be reopened is `unfinished`'s refusal, ahead of every write: it publishes under the ledger's lock
/// alone. [`changed`] reads whether a reuse
/// record of the cycle that is its start's own names a hit that a `reuse` read, and the count of the misses
/// that the reuse records carry and that fail at the recovery that read them: a carried miss was judged by
/// its own recovery's records, so it fails the cycle here as it does behind a scan that finished, with
/// `check:missed-fill` where no hit fails one of the two rules, and the report states the count under
/// `missed_carried`. A reuse record whose evidence
/// [`changed`] could not read is told and proves no hit here. [`checking`] asks it behind every standing exit
/// of 1 but one, the one that follows a scan that finished, where the standing check could not hand its report
/// on ([`unpublished`]): behind that one, and behind a standing exit of 2, which is that check's refusal of the
/// state
/// directory or of an input, it is not asked and nothing more is written.
///
/// Where the tap names a key or a reuse record such a hit, a hit fails the rule on an invalidated key, or a
/// carried miss fails,
/// `unfinished` publishes a report
/// `cell-check.<ordinal>` of its own, whose `scan` reads `unfinished`, which names the keys of the hits with
/// other bytes that the scan read in `other` and the keys of the hits at an invalidated version in
/// `invalidated`,
/// states in `reuse_other` whether a reuse record names such a hit and, in `scan_ended_at`, the key of the read
/// that got no answer, which reads null where the scan ended at another end, and returns the `RESULT` object,
/// which
/// reads `ok` false and `check:1`, or `check:2` where a served removal alone fails the cycle, or
/// `check:missed-fill` where a carried miss alone does, with the `CLOCK`
/// text, which names no source since no hit was timed. It returns `None` for a cycle with no
/// such hit and no such miss and for one whose interrupted start was not armed with `late`: such a check ends as the standing
/// check ended, with no result. The interrupted start is the latest earlier start with an accepted open, as
/// [`instants::earlier`] finds it, whose end record reads no clean stop, and its armed record alone tells
/// what it was armed with. `unfinished` reads no owner's record of that start and no other record of the
/// start history: a record of it that [`Interrupted::read`] refuses, for its session or for what it claims of
/// a hold or a range, and a start, tenure, ready or took record that the cell's reading of a clean stop
/// refuses, hide no hit that the tap read. A reuse record still names a hit only as [`changed`] admits it
/// against those records. A reservation beside no reuse record at a start up to `start` ([`cut_short`]) is
/// told, and the report of a failure names it under `refused`: it proves nothing here.
///
/// `start` is the last start that [`checking`] sampled ahead of the standing check, the one the tap's reads
/// are of. `unfinished` judges that start alone: where the cycle's last start, read again, is another one, or
/// answered under another session than its accepted open names (behind a refused open the standing check
/// adopts an owner, whose session is not compared), it returns an error ahead of every write, so one start's
/// reads give no `RESULT` and no report under another start.
///
/// # Errors
///
/// `unfinished` returns the refusal of a record it reads, of the ledger and of the report's publication, an
/// error for a
/// last start that is another than `start`, and an error that names both sessions for replies that came under
/// another session than that start's accepted open.
fn unfinished(
    exercise: &Exercise,
    start: u64,
    tapped: &Reads,
    seen: &Seen,
) -> Result<Option<(Value, String)>, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let workload = exercise.snapshot()?;
    let (last, opening) = last_open(exercise, &workload)?;
    if last != start {
        return Err(format!(
            "start {last} is another start than start {start}, which the standing check read"
        ));
    }
    let accepted = matches!(opening.open, Opened::Warm | Opened::Cold);
    if accepted && tapped.session.is_some() && tapped.session != opening.session {
        return Err(format!(
            "the standing check read start {start} under session {:?}, and its accepted open names {:?}",
            tapped.session, opening.session
        ));
    }
    // The cycle is one behind `late` by the start that the last start stands behind and that start's armed
    // record alone: no refusal of its owner's record, and none of another record of the start history, hides a
    // hit that the tap read.
    if !behind_late(dir, base, last)? {
        return Ok(None);
    }
    // The ledger's lock is taken once here and held through the reads below and the one publication, as
    // `concluded` holds the lock that the standing check left it: no two `check` commands of a state
    // directory publish at one time, and the rules read no row of another command.
    let (pattern, _) = exercise.shaped(&workload, None)?;
    let opened = Book::open(dir, &exercise.header())?;
    let (ledger, book) = opened.ok_or("the cycle holds no ledger")?;
    let held = Held {
        exercise,
        ledger: &ledger,
        loaded: sha256_of(&workload),
        named: std::cell::OnceCell::new(),
    };
    // What the reuse records of the cycle carry to this check: a hit with other bytes, or the count of the
    // misses that fail at the recovery that read them. A carried miss was judged by its own recovery's
    // records, so a scan that did not finish keeps it as it keeps a hit. No rule of this start's own check
    // follows a scan that did not finish, so the start's own record is judged here as the record of a start
    // below it is, by its own debt. What `changed` could not read is
    // told and proves nothing here.
    let (recorded, carried) = match changed(&held, &pattern, (last, false)) {
        Ok(Carried::Hit) => (true, 0),
        Ok(Carried::Misses(carried, _, unread)) => {
            if let Some(why) = unread {
                told(format_args!("{why}"));
            }
            (false, carried)
        }
        Err(why) => {
            told(format_args!("{why}"));
            (false, 0)
        }
    };
    // A reservation beside no reuse record, at a start up to this one, is a second reason beside what the
    // scan proves: it is told, and the report of a failure names it under `refused`. It proves nothing here.
    let cut = cut_short(dir, last).unwrap_or_else(Some);
    if let Some(cut) = &cut {
        told(format_args!("{cut}"));
    }
    let (other, removed) = misserved(tapped, &pattern, &ledger, exercise.peer.is_none());
    let failed_bytes = !other.is_empty() || recorded;
    if !failed_bytes && removed.is_empty() && carried == 0 {
        return Ok(None);
    }
    let rule = match (failed_bytes, removed.is_empty()) {
        (true, _) => "check:1",
        (false, false) => "check:2",
        (false, true) => "check:missed-fill",
    };
    let result = json!({
        "ok": false,
        "open": opening.open.word(),
        "reason_code": rule,
        "format_version": opening.format_version,
        "first_hit_ms": null,
        "refill_s": null,
    });
    let name = record_name("check", last);
    let text = commands::check_report(exercise, last, &result, 0);
    let mut report: Value =
        serde_json::from_str(text.trim_end()).map_err(|error| format!("{name}: {error}"))?;
    report["missed_fills"] = Value::Null;
    report["scan"] = "unfinished".into();
    report["scan_ended_at"] = json!(tapped.ended_at);
    report["instant"] = Instant::Late.word().into();
    report["other"] = json!(other);
    report["invalidated"] = json!(removed);
    report["reuse_other"] = recorded.into();
    // The count is stated beside the verdict that it gave and beside no other, as `judged` states it.
    if rule == "check:missed-fill" {
        report["missed_carried"] = carried.into();
    }
    if let Some(cut) = &cut {
        report["refused"] = cut.as_str().into();
    }
    report["no_result"] = Value::Null;
    let published = state::publish(dir, &name, format!("{report}\n").as_bytes());
    drop(book);
    published.map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let clock = json!({"source": "none", "boot_id": seen.boot, "start_boot_id": null});
    Ok(Some((result, clock.to_string())))
}

/// `unsent` reads whether the standing check owed a refill that it did not send, behind reads that were each
/// answered. That check refills a key whose first read missed and whose last ledger row is a fill behind two
/// opens, each under a session that the ledger's last row does not exceed. Behind a cold open that its rule on
/// the open takes ([`cold_admitted`]) it refills each such key. Behind a warm open whose segment clock reads
/// untrusted ([`Opening::emptied`]) it refills such a key only where that last row stands under another session
/// than the open's and the key is not the one of the first act of the pattern that the ledger lacks
/// ([`unwritten`]). It asks the ledger for the row's room ahead of each request. Where the ledger refuses
/// the room of the first of them, or the record of the misses that it would refill is refused ahead of them
/// ([`Missed::noted`]), the standing check ends with every read answered and no refill sent, as a
/// scan with no key to refill does: the tap cannot tell the two, and this reading does. It reads the last
/// start's open record, that start's clean stop and the ledger as the standing check read them, and only where
/// the tap saw a first read miss and no refill sent.
///
/// # Errors
///
/// `unsent` returns the refusal of the workload, of a record of the start history and of the ledger.
fn unsent(exercise: &Exercise, start: u64, tapped: &Reads) -> Result<bool, String> {
    if tapped.refill_sent || tapped.missed.is_empty() {
        return Ok(false);
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let workload = exercise.snapshot()?;
    let (last, opening) = last_open(exercise, &workload)?;
    let emptied = opening.emptied();
    if last != start
        || !(cold_admitted(&opening, clean(dir, last, &opening, base)?, exercise.event) || emptied)
    {
        return Ok(false);
    }
    let ledger = Book::open(dir, &exercise.header())?.map(|(ledger, _)| ledger);
    let Some((ledger, own)) = ledger.zip(opening.session) else {
        return Ok(false);
    };
    let rises = (ledger.lines.last()).is_none_or(|line| own >= line.session);
    // Behind an emptied open the standing check keeps a missed key only where the key's last row stands under
    // another session than the open's and the key is not the one of the pattern's first act with no row.
    let cut = match emptied {
        true => unwritten(&exercise.shaped(&workload, None)?.0, &ledger).map(|act| act.key),
        false => None,
    };
    let theirs = |key: u64| {
        let last = ledger.lines.iter().rev().find(|line| line.key == key);
        last.is_some_and(|line| line.session != own)
    };
    let kept = |key: u64| !emptied || (theirs(key) && Some(key) != cut);
    let owed = |(key, _): &(u64, u64)| tapped.missed.contains(key) && kept(*key);
    Ok(rises && filled(&ledger).iter().any(owed))
}

/// Whether a standing exit of 1 came behind a scan that finished, the one such exit that [`checking`] judges
/// no further. The standing check hands its report to its caller's publisher behind a scan that finished and
/// behind nothing else, so the exit is that one where the tap saw the scan finish ([`Reads::scanned`]) and the
/// standing check owed no refill that it did not send ([`unsent`]). [`checking`]'s publisher keeps the report
/// in memory and refuses only a report that is no UTF-8 text, so the standing check fails no publication in
/// the state directory. The one publication that can fail there is [`checking`]'s own, behind a standing exit
/// of 0 ([`concluded`]), which exits 1 with no `RESULT` itself. Every other exit of 1 of the standing check
/// came ahead of its report, whatever end it took. A record that [`unsent`] cannot read is told and proves no
/// refill owed.
///
/// Limit: between the last answer of its scan and that hand-over the standing check judges, and a refusal
/// of that judgment reads as a refused hand-over here. Its refusals are those of the history, which
/// that check read ahead of its first request and which the rows of its refills keep, and two that the scan's
/// own answers meet, one answer for each key and each hit in its key's slot. Behind a refused open that no
/// owner listens behind, the standing check makes no request, and each exit of 1 of it behind that answer
/// reads so as well.
fn unpublished(exercise: &Exercise, start: u64, tapped: &Reads) -> bool {
    let owed = || match unsent(exercise, start, tapped) {
        Ok(owed) => owed,
        Err(why) => {
            told(format_args!("{why}"));
            false
        }
    };
    tapped.scanned() && !owed()
}

/// The invalidation in flight behind the pattern's ledger rows, which excuses a miss of its key.
///
/// An idle record rules the invalidation out: the record of the interrupted start, the latest or an older one,
/// whose session wrote the pattern's last ledger row. A record is idle with no `ask`, no `in_flight` and an
/// `acked` equal to the count of its session's ledger rows: a hold's record, written on the turn the owner
/// parked, that names no act in flight and counts no acknowledgment beyond the rows. A hold's record of that
/// start that names no act in flight and counts one acknowledged act more than its session has rows leaves the
/// invalidation in flight: the owner acknowledged an act whose row the kill cost the ledger. So does a hold's
/// record of that start whose act in flight is that invalidation, by its word, its key and its version, an
/// answer to an
/// ask, which is older than the cut, a record of another session, and an absent one: the owner may have
/// applied the invalidation behind its last acknowledgment.
///
/// That count above the rows excuses a miss of the invalidation's key, and the callers stand [`unplaced`]
/// beside this reading. Where a reuse record or a check report stands at that start's own ordinal the
/// acknowledgment beyond the rows can be a refill's, and the cycle is no result ahead of this reading. Where
/// neither stands it is the invalidation's, which the owner acknowledged and which left no row: a miss of an
/// owed fill still fails the cycle, and a cycle in which nothing fails is no result.
///
/// Limit: an idle record does not show that the owner took no invalidation behind its last acknowledgment. An
/// invalidation that the wire took and ended with no acknowledgment, late or refused, leaves the same three
/// members, and the owner's record holds no count of the acts its wire took. `check` can therefore read
/// `check:missed-fill` for a key that the owner removed ahead of its hold.
///
/// # Errors
///
/// `in_flight` returns an error for a hold's record of the start whose session wrote the pattern's last ledger
/// row that names another act in flight than that invalidation: a fill, the invalidation of another key, or
/// the invalidation of that key at another version; and for one that names that invalidation in flight and
/// counts another number of acknowledged acts than its session has rows, which no owner writes. The
/// pattern's sender sends its acts in order and writes a row behind each acknowledgment, so the act in flight
/// at the hold of the pattern's writer is the first act with no row; a record that names another one places
/// no act of the pattern, and its cycle is no result: the miss of the invalidation's key is excused by no
/// record that the cycle's programs write.
pub(super) fn in_flight(
    pattern: &Pattern,
    ledger: &Ledger,
    interrupted: &[Interrupted],
) -> Result<Option<(usize, u64)>, String> {
    let lacking = unwritten(pattern, ledger).filter(|act| act.op == Op::Invalidate);
    let placed = lacking.and_then(|act| Some((pattern.steps().position(|step| step == act)?, act)));
    let Some((rows, act)) = placed else {
        return Ok(None);
    };
    let last = rows.checked_sub(1).and_then(|last| ledger.lines.get(last));
    let writer = last.map(|line| line.session);
    let mut parked = false;
    for start in interrupted {
        let hold = (start.record.as_ref()).filter(|record| record.ask.is_none());
        let Some(hold) = hold.filter(|_| writer.is_some() && start.session == writer) else {
            continue;
        };
        // The flight is that invalidation where it names the act's word, key and version: the owner's record
        // holds the version of the request, and the same word and key at another version is another act.
        let matching = |flight: &instants::Flight| {
            flight.op == Op::Invalidate.word()
                && (flight.key, flight.version) == (act.key, act.version)
        };
        let acted = |line: &&Line| Some(line.session) == start.session;
        let written = ledger.lines.iter().filter(acted).count() as u64;
        match &hold.in_flight {
            Some(flight) if matching(flight) && hold.acked == written => {}
            // The owner counts an act as acknowledged behind its flight's end, so a hold that names the
            // invalidation in flight counts no acknowledgment beyond its session's rows.
            Some(flight) if matching(flight) => {
                return Err(format!(
                    "the hold's record of start {} states the invalidation of key {} in flight and counts \
                     {} acknowledged acts beside the {written} rows of its session",
                    start.ordinal, flight.key, hold.acked
                ));
            }
            Some(flight) => {
                return Err(format!(
                    "the hold's record of start {} states the {} of key {} at version {} in flight, and \
                     the first act of the pattern with no ledger row is the invalidation of key {} at \
                     version {}",
                    start.ordinal, flight.op, flight.key, flight.version, act.key, act.version
                ));
            }
            None => {
                parked |= hold.acked == written;
            }
        }
    }
    Ok((!parked).then_some((rows, act.key)))
}

/// What the first act of the pattern that the ledger lacks binds at a recovery, where it binds anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lacking {
    /// An invalidation that may have been in flight, as [`in_flight`] reads it: the count of the pattern's rows
    /// in the ledger, and the key. It excuses a miss of its key.
    Flight(usize, u64),
    /// A fill that a recovery owes, as [`owing`] reads it: the key. A miss of its key fails the cycle.
    Owed(u64),
}

/// The owed fill that the ledger lacks: the key of the first act of the pattern that has no ledger row, where a
/// recovery owes that act and neither count of missed fills reads its key.
///
/// The act is a fill, and its key is no filled key of the ledger, no key whose last ledger row is a fill: the
/// standing check counts a missed fill, and [`misses`] judges one, only for a filled key, so a miss of this key
/// stands in neither count. A recovery owes the act where an interrupted start's record counts it as
/// acknowledged and owed: the start whose session wrote the pattern's last ledger row, or, where the ledger
/// holds no row of the pattern, one whose session holds no row, counts one more acknowledged act than its
/// session has rows, with an `owed` above those rows. The kill, or a call that ended with no reply, cost the
/// ledger that one row: the owner acknowledged the act, and its journal record lies inside the persisted prefix.
/// Every other record, and an absent one, names no such act. [`judged`] stands [`unplaced`] ahead of this
/// reading: beside a reuse record or a check report of the tenure of a hold with no act in flight, the
/// acknowledgment beyond the rows can be a refill's, and the cycle is no result.
pub(super) fn owing(
    pattern: &Pattern,
    ledger: &Ledger,
    interrupted: &[Interrupted],
) -> Option<u64> {
    let act = unwritten(pattern, ledger).filter(|act| act.op == Op::Fill)?;
    if filled(ledger).iter().any(|(key, _)| *key == act.key) {
        return None;
    }
    let rows = pattern.steps().position(|step| step == act)?;
    let last = rows.checked_sub(1).and_then(|last| ledger.lines.get(last));
    let writer = last.map(|line| line.session);
    let lacks = |start: &Interrupted| {
        let acted = |line: &&Line| Some(line.session) == start.session;
        let written = ledger.lines.iter().filter(acted).count() as u64;
        let wrote = match writer {
            Some(writer) => start.session == Some(writer),
            None => written == 0,
        };
        let owes = |record: &Record| record.acked == written + 1 && record.owed > written;
        wrote && start.record.as_ref().is_some_and(owes)
    };
    interrupted.iter().any(lacks).then_some(act.key)
}

/// `Ok` pairs the `RESULT` object with the `CLOCK` text to print. `Err` carries [`ruled`]'s reason.
pub(super) type Verdict = Result<(Value, String), String>;

/// Why [`judged`] gives no judgment: `why`, and whether the judgment's own selection read another start
/// record than the one that the standing check handed over. Behind such a selection the judged start is
/// unknown, and the command publishes nothing; every other refusal is one of a known start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unjudged {
    pub(super) relaunched: bool,
    pub(super) why: String,
}

impl From<String> for Unjudged {
    fn from(why: String) -> Self {
        Self {
            relaunched: false,
            why,
        }
    }
}

/// The report of the standing check as that check handed it to the publisher [`checking`] holds: the record's
/// name and the report's text. It stands under no name of the state directory.
pub(super) struct Handed {
    pub(super) name: String,
    pub(super) text: String,
}

impl Handed {
    /// The start whose report this is: the ordinal that the text states, where the record's name is the name of
    /// that start's check report. `None` for a text that is no object with a `u64` `ordinal`, and for one that
    /// states another start than its name's.
    fn start(&self) -> Option<u64> {
        let report = serde_json::from_str::<Value>(self.text.trim_end()).ok()?;
        let ordinal = report.as_object()?.get("ordinal")?.as_u64()?;
        (record_name("check", ordinal) == self.name).then_some(ordinal)
    }
}

/// `read_start` returns the ordinal judged by the standing check, whose report is `handed`. `start` is the
/// start that check selected, and `launch` is the digest of that start's record as the check read it for its
/// clock, which the check leaves its caller ([`commands::Kept`]). `read_start` returns `start` only where the
/// record under its name has that digest at this read, as [`super::reading::launched`] reads it: a record
/// that another launch wrote under the same ordinal names another start, and a record that does not read
/// names none. It holds the record to the digest behind no later start and behind one. Where `start` is no
/// more the last start, it returns `start` only where, beside that, the one open record, listed from `start`
/// to the last start, that names `session`, the session of the check's first reply, is the open of `start`,
/// and no check report stands in the state directory above that start's, up to the last start: such a report
/// stands under a later start's name. In both cases `handed` is the returned start's report, as
/// [`Handed::start`] reads it.
///
/// `adopted` states that the standing check connected behind a refused open, so that the owner it read is one
/// it adopted. The session of an adopted owner's reply names the start that answered and not the start the
/// check selected and reported under, so behind a later start the two witnesses name no start.
///
/// # Errors
///
/// `read_start` returns an error if `last_start` fails, and if `handed` is no report of the start the other
/// witnesses name. It returns an error if the digest of the record under the name of `start` is another than
/// `launch` at this read, and if that record does not read here: the record that gave the standing check its
/// clock is then not the one that stands, and the start that check judged is unknown. If a later start began,
/// it returns an error if the check read behind a refused open, if the check read no reply, if a listed open
/// record in the interval cannot be read as an open record or left its name behind the listing (a start with
/// no listed open record, and an open record that reads refused, name no session and are no error), if the
/// count of opens that name `session` is not one, if the open records or the check reports cannot be listed,
/// if a check report stands in the interval above the start that open names, or if that open is the open of
/// another start than `start`: the digest is of the record of `start` and admits no other start.
pub(super) fn read_start(
    exercise: &Exercise,
    (start, launch): (u64, &str),
    (session, adopted): (Option<u64>, bool),
    handed: &Handed,
) -> Result<u64, String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    let own = handed.start();
    // `timed` holds the record under the name of `start` to the digest of the bytes that gave the standing
    // check its clock. A record that does not read has no digest and counts as another record.
    let timed = || match super::reading::launched(dir, start).as_deref() == Some(launch) {
        true => Ok(()),
        false => Err(format!(
            "{} is another record than the one that gave the standing check the clock of start {start}",
            record_name("start", start)
        )),
    };
    if last == start {
        timed()?;
        return match own == Some(start) {
            true => Ok(start),
            false => Err(format!(
                "{} is no report of start {start}, the last start",
                handed.name
            )),
        };
    }
    if adopted {
        return Err(format!(
            "start {last} began while the standing check ran behind the refused open of start {start}, and \
             the session of an adopted owner names no start that the check selected"
        ));
    }
    let Some(session) = session else {
        return Err(format!(
            "start {last} began while the standing check ran, and that check read no reply that names \
             its start"
        ));
    };
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let listed = |kind: &str| {
        let unlisted = |error: std::io::Error| format!("the {kind} records: {:?}", error.kind());
        let mut found = ordinals(dir, kind).map_err(unlisted)?;
        found.retain(|ordinal| (start..=last).contains(ordinal));
        found.sort_unstable();
        Ok::<_, String>(found)
    };
    let mut named = Vec::new();
    for ordinal in listed("open")? {
        let open = opened(dir, ordinal, &any_launch)?;
        let (open, _) =
            open.ok_or_else(|| format!("{} left its name", record_name("open", ordinal)))?;
        let accepted = matches!(open.open, Opened::Warm | Opened::Cold);
        if accepted && open.session == Some(session) {
            named.push(ordinal);
        }
    }
    let [judged] = named[..] else {
        return Err(format!(
            "{} starts from start {start} to start {last} opened under session {session}, which the \
             standing check read under",
            named.len()
        ));
    };
    let unnamed = |name: &str| {
        format!(
            "{name} is no report of start {judged}, the one start from start {start} to start {last} that \
             opened under session {session}, which the standing check read under"
        )
    };
    // A report above the judged start's stands under a later start's name: the standing check's report is
    // then not the newest of the interval, and the witnesses name no start.
    if let Some(above) = listed("check")?.pop().filter(|highest| *highest > judged) {
        return Err(unnamed(&record_name("check", above)));
    }
    if own != Some(judged) {
        return Err(unnamed(&handed.name));
    }
    // The digest is of the record of the start that the standing check selected. It admits no other start,
    // and it holds that start's record behind a later start as behind none.
    if judged != start {
        return Err(format!(
            "start {judged} opened under session {session}, which the standing check read under, and that \
             check selected start {start}, whose record gave its clock"
        ));
    }
    timed()?;
    Ok(judged)
}

/// `changed` reads what the reuse records of the cycle's starts carry to the `check` of start `last`: a hit
/// with other bytes that the record of a start up to `last` names, or the count of the misses that the records
/// of earlier recoveries name and that fail there. It reads the record of each start up to
/// `last` whose open was accepted, as [`accepted_opens`] lists them, and whose reuse record stands and is that
/// start's own. `reuse` publishes its record behind an accepted open alone, so a reuse record at a start whose
/// open was refused, and one at an ordinal that holds no open record, is no record of a `reuse` of the cycle: it
/// is passed over ahead of its read, whatever it names. Behind an interrupted start the record is the
/// start's own as [`admitted`] reads it against the start that [`Interrupted::read`] finds behind it, whose
/// record [`Interrupted::halved`] holds to the exercise's count of keys. Where the
/// start stands behind no interrupted start, in the pattern's own tenure and behind a clean stop, the record is
/// its own where it is the one that [`reusing`] writes there: it names no earlier start and no range, and its
/// counts and its list of keys are those [`written`] holds. A hit with other bytes in a record of either kind
/// stands for the `check`
/// of its start and of every later start of the cycle. `changed` holds a record that names a key to the filled
/// keys that its pass could read: those of the ledger's rows ahead of the record's own first count, as
/// [`domain_ahead`] reads them, behind an interrupted start and behind none. It reads them from the bytes of
/// the ledger that the standing check holds, whether the ledger still stands under its name or has left it:
/// the name decides nothing of what a pass could read. A key that a row behind that count first filled admits
/// no record, a key that a later row invalidated still does, and a record whose first count is 0 lists no key
/// that its pass could read. A record whose first count takes in a row under a later session than that of its
/// own start's open is refused ahead of the hit and of the miss that it names, behind an interrupted start and
/// behind none: no writer makes one, since the pass ran ahead of each such row. Where
/// those rows refuse a record and the whole ledger admits it, a row behind that count is what admits it: no
/// read of its pass saw that row, and the ledger does not show that the record names nothing, so its evidence
/// is unread and the cycle
/// is no result, with no pass and no `check:1`. That holds for a record that names a hit with other bytes or
/// a miss: a record that names neither is passed over ahead of its admission, as
/// before. A hit with other bytes of a key that those rows show as filled stands ahead of the
/// refusal of a ledger that has left its name. Whatever the
/// ledger, it holds each key of the list below the exercise's count of keys, which no pass reads past.
///
/// A miss that the record of an earlier recovery names is carried to the `check` of each later start: where
/// the record of a start below `last` stands behind an interrupted start, is admitted, names no hit with other
/// bytes and names a key that missed, [`unserved`] judges its misses at that recovery, by the rules of that
/// recovery's own `check`, and `changed` returns
/// the sum of those that fail. The record of `last` itself carries none where `ruled` holds, the rules of
/// that start's own `check` following this call ([`judged`]), and the lookup of the start that
/// `last` stands behind reads an interrupted start: those rules then read it. Where that
/// lookup fails, it shows no such start, and the error is the record's as for a start below: a miss that
/// the record names is then unread, and the cycle does not pass by it. Where `ruled` does not hold, behind a
/// scan that did not finish ([`unfinished`]), no rule follows, and the record of `last` is judged as the
/// record of a start below it is.
/// A miss that a record of a start behind no interrupted start names is judged where no start below that
/// start was interrupted, as [`uninterrupted`] reads the end records: in the pattern's own tenure, with no
/// start below it, and behind clean stops alone. [`unserved_alone`] counts the misses that fail there, those
/// of a key whose last act ahead of the record's pass is a fill under the record's own session, and names
/// as unread the miss of a key that an earlier session filled, which no record of this check judges;
/// `changed` adds the count to its own, for the record of `last` as for a record below it: no rule of that
/// start's own `check` reads them otherwise, so a filled key that missed in such a tenure and is served again
/// behind a restart would leave the verdict. The judgment reads the ledger, so for such a record a ledger
/// that has left its name is an error. Behind an older interruption the misses of such a record are judged
/// by no rule, as before: the record is held to the keys that its pass could read and to nothing else.
/// A record that names no key with other bytes and no key that missed is read no further.
///
/// Each listed record reads as one of three: a proven hit or count of misses, nothing of either, or evidence
/// that was not read. A record names nothing of either where it was read and names no key with other bytes and
/// no key that missed, whatever start it stands behind. The evidence
/// is unread where the record's read fails, where its bytes are no reuse record of its start, where the listing
/// named it and its read does not find it, and, for a record that names a key with other bytes or a miss,
/// where the lookup
/// of the start it stands behind fails, the failed read and the refused record of that start alike: the readers
/// return each failure as text, so a read that failed is not told from bytes that were read and refused, and
/// both leave unread what the record may prove. What a record names is unread as
/// well where the record is not its start's own (one that [`admitted`] refuses, one at a start behind no
/// interrupted start that names an earlier start or a range or that [`written`] refuses, and one that lists a
/// key at or above the exercise's count of keys): such a record fails no cycle by the hit or the miss that it
/// names, and no cycle passes by it, at the judged start as at a start below it. The misses of an admitted
/// record are unread where the ledger has left its name and where [`unserved`]
/// returns another error, a rule that withholds a result at that recovery among them, and a ready record of
/// that recovery's start that names another workload than the judged cycle's: a miss that may fail
/// is then not passed over as one that passes. One record is left to the rules of the judged start's own
/// `check`: that start's record behind an interrupted start, where it names a miss and no hit with other
/// bytes. They refuse it there. The error of such a record names the record. `changed` reads
/// the listed records by rising ordinal and returns at the first proven hit, so a record behind that hit is
/// not read.
///
/// # Errors
///
/// `changed` returns the failure of the listing of the reuse records; where a reuse record is listed up to
/// `last`, the error of [`accepted_opens`]; and, where no record proves a hit and none carries a miss that
/// fails, the
/// error of the first record whose evidence was not read: a record that may name a hit, or a miss that
/// fails, is then not passed over as one that names none. Beside a carried miss that fails, that record is
/// no error: the count stands, and [`Carried::Misses`] names beside it the first thing that was not read, a
/// record or a rule of a recovery's own check (PROVEN-MISS).
fn changed(
    held: &Held<'_>,
    pattern: &Pattern,
    (last, ruled): (u64, bool),
) -> Result<Carried, String> {
    let (base, keys) = (&held.exercise.base, held.exercise.keys);
    let dir = base.state.as_path();
    let unlisted = |error: std::io::Error| format!("the reuse records: {:?}", error.kind());
    let mut recoveries = ordinals(dir, "reuse").map_err(unlisted)?;
    recoveries.retain(|recovery| *recovery <= last);
    recoveries.sort_unstable();
    recoveries.dedup();
    let none = || Carried::Misses(0, BTreeSet::new(), None);
    if recoveries.is_empty() {
        return Ok(none());
    }
    // Only a start whose open was accepted holds a reuse record of the cycle.
    let opens = accepted_opens(dir, base, last)?;
    // An `Ok` is what the record proves, a hit or a count of misses that fail; an `Err` is evidence that was
    // not read. `session` is the session of the accepted open of the record's own start, by which
    // `unserved_alone` charges the misses of a record behind no interruption.
    let met = |&(recovery, session): &(u64, u64)| -> Result<Carried, String> {
        let name = record_name("reuse", recovery);
        let reused: Option<Reused> = Reused::read(held.exercise, recovery)?;
        let Some(reused) = reused else {
            return Err(format!(
                "{name} left its name behind the listing of the reuse records"
            ));
        };
        let (hit, named) = (!reused.other.is_empty(), !reused.missed.is_empty());
        // The record of `last` carries its misses where no rule of that start's own check follows this call.
        let carries = (recovery < last || !ruled) && named;
        if !hit && !named {
            return Ok(none());
        }
        // A record that this check refuses proves neither a hit nor a miss, and it does not show that there was
        // none: what it names is unread evidence, at the judged start as at a start below it.
        let refused = |why: String| Err(format!("{name}: {why}"));
        // Where the rows ahead of its own first count refuse a record and the whole ledger admits it, a row
        // behind that count is what admits it. No read of its pass saw that row, and the ledger does not show
        // that the record names nothing either: its evidence is unread, and the cycle is no result.
        let behind_its_count = |why: String| {
            format!(
                "{name}: {why}, and the whole ledger admits the record: a row behind the first count of the \
                 pass of start {recovery} is what admits it, so what it names is not read"
            )
        };
        // No pass reads a key at or above the exercise's count of keys, whatever the ledger holds. The rule
        // stands behind the lookup of the start that the record stands behind, so a lookup that fails leaves
        // the record unread.
        let beyond = reused.keys.iter().find(|key| **key >= keys).map(|key| {
            format!(
                "the reuse record lists key {key} as read, which no reuse writes: the exercise holds {keys} \
                 keys"
            )
        });
        // The pass of a start ran ahead of each row that a later session wrote, so no `reuse` writes a first
        // count that takes in such a row. A record that states one is refused here, ahead of the hit and of the
        // miss that it names, whatever start it stands behind.
        let seen = ahead(held.ledger, reused.pass[0]);
        if let Some(line) = seen.lines.iter().find(|line| line.session > session) {
            return refused(format!(
                "the first count of the reuse record takes in a row under session {}, a later one than \
                 session {session} of the open of start {recovery}, which no reuse writes",
                line.session
            ));
        }
        let lookup = Interrupted::read(dir, base, recovery);
        // The record of the judged start that names no hit, behind an interrupted start: the rules of its own
        // `check` read its misses. Only a lookup that read such a start hands the record on. One that failed
        // showed none, so its error is the record's, as for a start below.
        if !hit && !carries && matches!(lookup, Ok(Some(_))) {
            return Ok(none());
        }
        let Some(interrupted) = lookup.map_err(|why| format!("{name}: {why}"))? else {
            if let Some(beyond) = beyond {
                return refused(beyond);
            }
            // Behind no interrupted start `reusing` writes no earlier start and no range, with a pass's counts
            // and list of keys.
            if reused.earlier.is_some() || reused.ranges > 0 || reused.covered > 0 {
                return refused(format!(
                    "the reuse record names an earlier start or a range, and start {recovery} stands behind \
                     no interrupted start"
                ));
            }
            // A hit with other bytes is judged first and asks nothing of the ledger's name: the miss that
            // the record names beside it asks for nothing that the hit needs.
            // A miss that the record names with no such hit is judged where no start below the record's was
            // interrupted, the pattern's own tenure among them, by the fills that such a tenure could read
            // and that bind it. That judgment reads the rows under the ledger's name, so a ledger that has
            // left its name leaves the miss unread.
            let unread = |why: String| format!("{name}: {why}");
            let whole = match named && !hit {
                true => uninterrupted(dir, base, (recovery, &opens)).map_err(unread)?,
                false => false,
            };
            // The record is held to the keys that its pass could read, by the bytes of the ledger that the
            // standing check holds: whether the ledger still stands under its name decides nothing of them.
            let filled = domain(&seen);
            return match written(&reused, Some(&filled)) {
                Ok(()) if hit => Ok(Carried::Hit),
                Ok(()) if whole => {
                    let own = (recovery, session, &opens[..]);
                    let (failing, beside) =
                        unserved_alone(held, pattern, own, &reused).map_err(unread)?;
                    let count = failing.len() as u64;
                    Ok(Carried::Misses(count, failing, beside.map(unread)))
                }
                Ok(()) => Ok(none()),
                Err(why) if written(&reused, Some(&domain(held.ledger))).is_ok() => {
                    Err(behind_its_count(why))
                }
                Err(why) => refused(why),
            };
        };
        (interrupted.halved(keys)).map_err(|why| format!("{name}: {why}"))?;
        if let Some(beyond) = beyond {
            return refused(beyond);
        }
        let filled = domain(&seen);
        match admitted(&interrupted, Some(&reused), Some(&filled)) {
            Ok(_) if hit => Ok(Carried::Hit),
            Ok(_) => {
                let read = (&reused, Some(&filled));
                let unserved = unserved(held, pattern, (recovery, &opens), read);
                let named = |why: String| format!("{name}: {why}");
                unserved
                    .map(|(failing, beside)| {
                        Carried::Misses(failing, BTreeSet::new(), beside.map(named))
                    })
                    .map_err(named)
            }
            Err(why)
                if admitted(&interrupted, Some(&reused), Some(&domain(held.ledger))).is_ok() =>
            {
                Err(behind_its_count(why))
            }
            Err(why) => refused(why),
        }
    };
    let (mut unread, mut failing, mut own) = (None, 0, BTreeSet::new());
    for start in (opens.iter()).filter(|(ordinal, _)| recoveries.contains(ordinal)) {
        match met(start) {
            Ok(Carried::Hit) => return Ok(Carried::Hit),
            Ok(Carried::Misses(unserved, keys, beside)) => {
                failing += unserved;
                if start.0 == last {
                    own = keys;
                }
                if let Some(why) = beside {
                    unread.get_or_insert(why);
                }
            }
            Err(why) => {
                unread.get_or_insert(why);
            }
        }
    }
    // PROVEN-MISS: a miss that fails at its recovery stands beside a record whose evidence was not read.
    match beside(failing, unread) {
        (Some(why), _) => Err(why),
        (None, named) => Ok(Carried::Misses(failing, own, named)),
    }
}

/// Whether every start of `opens` below `recovery` ended in a clean stop, so that no interruption stands
/// ahead of the tenure of `recovery`: the pattern's own tenure, with no start below it, and a tenure behind
/// clean stops alone.
///
/// # Errors
///
/// The refusal of an end record that it reads.
fn uninterrupted(
    dir: &Path,
    base: &Base,
    (recovery, opens): (u64, &[(u64, u64)]),
) -> Result<bool, String> {
    for &(ordinal, _) in opens.iter().filter(|(ordinal, _)| *ordinal < recovery) {
        if end_status(dir, ordinal, base)? != Some(0) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `ran_under` holds the tenure of start `start` to the workload that the judgment reads the cycle by:
/// `loaded`, the digest of that workload. The start's ready record names the workload that its owner loaded,
/// which its `reuse` held to its own.
///
/// # Errors
///
/// The refusal of the ready record, as the cell's reader of that record reads it, and an error where the
/// record names another workload's digest or where none stands confirmed: the misses that the `reuse` of
/// that start recorded are then unread evidence.
fn ran_under(dir: &Path, start: u64, base: &Base, loaded: &str) -> Result<(), String> {
    match ready_state(dir, start, base)? {
        Some((named, _)) if named != loaded => Err(loaded_another(start)),
        Some((_, true)) => Ok(()),
        _ => Err(format!(
            "the owner of start {start} left no ready record behind its open"
        )),
    }
}

/// Whether one accepted open of `opens` alone names `session`. The session does not tell the rows of two such
/// opens apart, so a tenure that no interruption stands ahead of is charged by its session alone only where
/// this holds, by [`unserved_alone`] and by [`recorded_alone`] alike.
fn sole(opens: &[(u64, u64)], session: u64) -> bool {
    opens.iter().filter(|(_, named)| *named == session).count() == 1
}

/// `unserved_alone` judges the keys that `reused` names as missed, the admitted reuse record of start
/// `recovery`, which opened under `session` and which no interruption stands ahead of ([`uninterrupted`]). It
/// reads the ledger's rows ahead of the record's own `pass`, its first count: a row behind that count is one
/// that the pass, a later `check` that refilled a key or a later start appended, and charges nothing. No row
/// ahead of the count stands under a later session than the start's: [`changed`] refuses a record whose first
/// count takes in such a row.
///
/// It returns the keys whose miss fails, and beside them the refusal of the misses that no record of
/// this check judges. A miss fails where the key's last act among those rows is a fill under the record's
/// own session and one accepted open of the cycle alone names that session: the tenure's own owner
/// acknowledged the fill and serves what it acknowledged, so the key was lost by an owner that no kill
/// interrupted, whatever a later recovery serves. The pattern's first act with no row among those rows,
/// where it is an invalidation, may have been applied and excuses the miss of its key. Each other missed
/// key that those rows show as filled, by an earlier session or under a session that two accepted opens
/// name, is neither a failure nor a pass. A clean stop settles what its owner acknowledged, but the next
/// open may rightly load less, as a cold open does and a warm one under an untrusted clock, and this check
/// holds no record of that load that it can hold to the ledger; and the rows of two opens under one session
/// cannot be told apart. So whether the cache owed such a key at the record's open, no record of this check
/// proves: the refusal names the start, the first such key and the session of its fill.
///
/// # Errors
///
/// The refusal of a ledger that has left its name, the error of [`ran_under`] for the record's start, and
/// the refusal of a row under a session that no start of `opens` names, as [`unbound`] reads the rows.
fn unserved_alone(
    held: &Held<'_>,
    pattern: &Pattern,
    (recovery, session, opens): (u64, u64, &[(u64, u64)]),
    reused: &Reused,
) -> Result<(BTreeSet<u64>, Option<String>), String> {
    let base = &held.exercise.base;
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    ran_under(base.state.as_path(), recovery, &any_launch, &held.loaded)?;
    // The rows that the pass could read: those ahead of its own first count.
    let read = ahead(held.ledger()?, reused.pass[0]);
    if let Some(why) = unbound(&read, opens) {
        return Err(why);
    }
    let flight = in_flight(pattern, &read, &[])?;
    // The record's own session binds where one accepted open alone names it. Every session of the rows
    // binds only to tell a miss that no session's fill accounts for from one that this check cannot judge.
    let own = sole(opens, session).then_some((session, u64::MAX));
    let own: Vec<(u64, u64)> = own.into_iter().collect();
    let written: BTreeSet<u64> = read.lines.iter().map(|line| line.session).collect();
    let every: Vec<(u64, u64)> = written.into_iter().map(|under| (under, u64::MAX)).collect();
    let fails = |sessions: &[(u64, u64)], key: u64| {
        misses(&read, sessions, &BTreeSet::from([key]), flight).0 > 0
    };
    let (mut failing, mut unproven) = (BTreeSet::new(), None);
    for &key in &reused.missed {
        if fails(&own, key) {
            failing.insert(key);
        } else if fails(&every, key) && unproven.is_none() {
            let under = read.last(key).map_or(session, |line| line.session);
            let whose = match under == session {
                true => "which more than one accepted open of the cycle names",
                false => "an earlier session than the start's own",
            };
            unproven = Some(format!(
                "start {recovery} names the miss of key {key}, whose last fill ahead of its pass stands \
                 under session {under}, {whose}: whether the cache owed that key at the open of start \
                 {recovery}, no record of this check proves"
            ));
        }
    }
    Ok((failing, unproven))
}

/// `recorded_alone` returns the keys whose miss fails among `earlier`, the keys that the record of the checks
/// of the judged start `last` names with the count of the ledger's rows at each key's latest miss, where that
/// start stands behind no interrupted start, and beside them the refusal of the misses that it cannot place.
/// The start opened under `session`. Such a tenure owes the fills of its own session: a key fails where the
/// ledger, cut at the count of rows that the record holds for the key, ends for that key with a fill under
/// `session` that this tenure sent, and [`misses`] charges the miss of it. Its owner acknowledged that fill and
/// missed the key, and a check that refilled the key leaves the next check a hit of it. A refill behind the miss
/// lies past that count and makes no debt. A fill of an earlier session makes none here either: what a clean stop
/// and the open behind it owe of earlier sessions stays with the standing check's own rules, which know what
/// the open was to drop. The pattern's first act with no row in the cut ledger, where it is an invalidation,
/// may have been applied: it excuses the miss of its key where no fill under `session` stands behind its place
/// among the rows. A record that names no key asks no read.
///
/// A fill is this tenure's own by one of three grounds. The record dates it: each count was read by a check of
/// this launch, so a row at or past the lowest count that the record holds was appended in this tenure,
/// whichever opens name the session. Start 1 has no start below it. Or one accepted open of the cycle alone
/// names the session ([`sole`]). A fill with none of them may be another open's: its key takes no failing key
/// away, and the refusal names the record, the first such key and the session. The record holds a key's
/// latest miss alone, so a later miss can raise the lowest count past a fill that it dated before.
///
/// # Errors
///
/// The refusal of a ledger that has left its name and the error of [`in_flight`]. An error of
/// [`accepted_opens`] is no error here: it is the refusal beside the failing keys.
fn recorded_alone(
    held: &Held<'_>,
    pattern: &Pattern,
    (last, session): (u64, u64),
    earlier: &BTreeMap<u64, u64>,
) -> Result<(BTreeSet<u64>, Option<String>), String> {
    let (mut failing, mut undated) = (BTreeSet::new(), BTreeSet::new());
    let Some(&lowest) = earlier.values().min() else {
        return Ok((failing, None));
    };
    let ledger = held.ledger()?;
    for (&key, &rows) in earlier {
        let read = ahead(ledger, rows);
        let Some(fill) = read.last(key).filter(|line| line.session == session) else {
            continue;
        };
        let flight = in_flight(pattern, &read, &[])?;
        let own = [(session, u64::MAX)];
        if misses(&read, &own, &BTreeSet::from([key]), flight).0 > 0 {
            // A row's `seq` is its place in the ledger.
            match last == 1 || fill.seq >= lowest {
                true => failing.insert(key),
                false => undated.insert(key),
            };
        }
    }
    let Some(key) = undated.first() else {
        return Ok((failing, None));
    };
    let (base, name) = (&held.exercise.base, record_name(instants::MISSED, last));
    let unclear = match accepted_opens(&base.state, base, last) {
        Ok(opens) if sole(&opens, session) => {
            failing.append(&mut undated);
            None
        }
        Ok(_) => Some(format!(
            "{name} names the miss of key {key}, whose last fill ahead of that miss stands under session \
             {session}, which more than one accepted open of the cycle names: whether start {last} owed that \
             key, no record of this check proves"
        )),
        Err(why) => Some(format!("{name}: {why}")),
    };
    Ok((failing, unclear))
}

/// What the reuse records of a cycle's starts carry to a `check`, as [`changed`] reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Carried {
    /// A reuse record that is its start's own names a hit with other bytes.
    Hit,
    /// No record names such a hit: the count of the misses that the records of earlier recoveries name and
    /// that fail at the recovery that read them, 0 where none does; the keys of that count which the last
    /// start's own record names behind no interruption; and, beside a count above 0, the first
    /// thing that the judgment could not read, a record or a rule of a recovery's own check.
    Misses(u64, BTreeSet<u64>, Option<String>),
}

/// The cycle's ledger as the judgment of one `check` holds it: the ledger that [`checking`] hands to [`judged`]
/// under the lock it keeps, as the standing check read it. The judgment opens that ledger no second time. It
/// asks [`ledger_named`] once, at the ledger's first use, by the first reuse record that names a key to judge
/// or by the rules behind those records, and keeps that answer as it came. `loaded` is the digest of the
/// workload that the judgment reads the cycle by.
struct Held<'e> {
    exercise: &'e Exercise,
    ledger: &'e Ledger,
    loaded: String,
    named: std::cell::OnceCell<Result<(), String>>,
}

impl Held<'_> {
    /// `ledger` returns the handed ledger behind the one answer of [`ledger_named`], or that answer's refusal:
    /// a ledger that has left its name among them.
    fn ledger(&self) -> Result<&Ledger, String> {
        let dir = self.exercise.base.state.as_path();
        let named = self.named.get_or_init(|| ledger_named(dir));
        named.as_ref().map(|()| self.ledger).map_err(Clone::clone)
    }
}

/// `unserved` counts the keys whose miss fails at the recovery `recovery`, a start below the judged one, among
/// those that `reused`, its admitted reuse record, names as missed. It judges them as that recovery's own
/// `check` does: against the ledger and the records of the interrupted starts of the cycle as that recovery
/// stands behind them, each held to the exercise's keys by [`Interrupted::halved`]. It reads those records
/// itself, behind the read that admitted `reused`, and admits `reused` again against the latest of them, over
/// `filled`, the keys that [`changed`] held the record to at its first admission: the
/// misses are judged by the records that admit the record that names them. The rows that bind are those
/// of [`binding`] for those starts, and the invalidation in flight is the one [`in_flight`] reads from them. A
/// row of a later session binds nothing there, and the misses are charged by the rows that the record's pass
/// could read, those of [`ahead`] for its first count: a row behind that count, the invalidation of a later
/// round among them, excuses no miss that the pass read ahead of it.
///
/// Behind a start that was armed with `late` that `check` holds the late order of [`ruled`]. So the latest of
/// those starts takes its settle record ([`Interrupted::with_settle`]), and `unserved` asks the rules on
/// the records alone: [`withheld_by`] with an event's rule that names nothing, and [`unrecorded`] behind it. It
/// asks neither [`unreached`] nor [`unfilled`] there: in the late order those rules of the event cut only a cycle
/// in which nothing fails, so a miss that fails is counted whatever they name, and a miss that passes is a judged
/// miss and counts 0.
///
/// # Errors
///
/// `unserved` returns the refusal of a ledger that has left its name, of the recovery's open record, which is an error where
/// it left its name, of the recovery's ready record, which the cell's reader of that record reads, and an error
/// where that record names another workload's digest than the judged cycle's or where none stands whole: the
/// recovery then ran under a workload that this judgment does not read its misses by, so they are unread and
/// none is charged. It returns the refusal of a record of an interrupted start, the settle record of the latest among them, and the
/// errors of [`unplaced`] and of [`in_flight`].
/// It returns an error
/// where an open record that it reads is another open than the accepted one of its ordinal in `opens`: the
/// recovery's own, an interrupted start's, by its session, and any accepted open of the list as it reads
/// again behind the interruptions. The debt of each start is taken from `opens` and the interruptions from
/// those reads, so the two then name no one history, and the check takes the way out of a history it cannot
/// tell: no result. It returns an error
/// where the list of that recovery's interruptions is empty, though its reuse record was admitted against an
/// interrupted start, which a record that changed between the two reads alone gives, the refusal of
/// [`admitted`] where the latest of them admits `reused` no more, and the rule that
/// [`withheld`] names for those starts, behind the recovery's ordinal, where one withholds a result
/// there, behind `late` the rule on the records that the late order names: a miss that the recovery's own
/// `check` could not have judged is judged by no later one. A miss that fails there stands ahead of such a
/// rule where the rules that place the ledger's rows name nothing, as [`misplaced`] asks them: `unserved`
/// then returns the count with the rule's words beside it, and it returns them so beside the refusal of an
/// acknowledged invalidation that left no row (PROVEN-MISS). It returns
/// the error from [`withheld`]'s final rule if a start stopped cleanly before the most recent interruption and
/// shares a session with another accepted `opens` entry: [`binding`] can attribute the other start's rows to
/// the clean start, so `unserved` leaves the miss unjudged.
fn unserved(
    held: &Held<'_>,
    pattern: &Pattern,
    (recovery, opens): (u64, &[(u64, u64)]),
    (reused, filled): (&Reused, Option<&BTreeSet<u64>>),
) -> Result<(u64, Option<String>), String> {
    let (base, keys) = (&held.exercise.base, held.exercise.keys);
    let (dir, ledger) = (base.state.as_path(), held.ledger()?);
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let Some((opening, _)) = opened(dir, recovery, &any_launch)? else {
        return Err(format!(
            "{} left its name behind the listing of the open records",
            record_name("open", recovery)
        ));
    };
    // The debt is taken from `opens`, and the interruptions from the reads of the open records below. Each
    // open that those reads take is held to the accepted open of its ordinal, and the list is read again
    // behind them, so the debt and the interruptions come from one open of each ordinal.
    let listed = |ordinal: u64| {
        let open = opens.iter().find(|(open, _)| *open == ordinal);
        open.map(|&(_, session)| session)
    };
    let moved = |ordinal: u64| {
        format!(
            "the open record of start {ordinal} reads another open than the accepted one that the list of \
             the cycle's opens took, so the history that the reuse of start {recovery} stood behind is \
             unknown"
        )
    };
    let own = matches!(opening.open, Opened::Warm | Opened::Cold);
    if listed(recovery) != opening.session.filter(|_| own) {
        return Err(moved(recovery));
    }
    // The recovery ran under the workload that its start's ready record names, which its `reuse` held to its
    // own workload. Under another workload than the judged cycle's, and where no ready record of that start
    // reads, the misses that the reuse recorded are unread evidence.
    ran_under(dir, recovery, &any_launch, &held.loaded)?;
    let mut interrupted = Interrupted::all(dir, base, (recovery, &opening))?;
    let other = |start: &&Interrupted| listed(start.ordinal) != start.session;
    if let Some(start) = interrupted.iter().find(other) {
        return Err(moved(start.ordinal));
    }
    let bound = opens.last().map_or(recovery, |&(ordinal, _)| ordinal);
    if accepted_opens(dir, base, bound)? != opens {
        return Err(format!(
            "the accepted opens of the cycle read another list behind the read of the interruptions of \
             start {recovery} than ahead of it, so the history that the reuse of start {recovery} stood \
             behind is unknown"
        ));
    }
    interrupted
        .iter()
        .try_for_each(|start| start.halved(keys))?;
    let Some(latest) = interrupted.pop() else {
        return Err(format!(
            "the reuse record of start {recovery} names an interrupted start, and the records of start \
             {recovery} show none that it stands behind"
        ));
    };
    // The latest interruption takes its settle record, as `judged` gives it to the judged start's:
    // behind a start that was armed with `late` the rules on the records read it. A settle record that does
    // not read is the refusal of those rules, in the place of the words on a settle record that is absent.
    let (latest, unsettled) = latest.with_settle(dir, base);
    interrupted.push(latest);
    let latest = &interrupted[interrupted.len() - 1];
    // The record is admitted against the interruptions that its misses are judged by, and not against an
    // earlier read of them alone, over the keys that the first admission held it to.
    admitted(latest, Some(reused), filled)?;
    let unrowed = unplaced(dir, pattern, ledger, &interrupted)?;
    let read = (ledger, stream_of(pattern, ledger));
    // Behind `late` the rules on the records cut in the late order of `ruled`, and no rule of the event is
    // asked: at the recovery's own `check` those cut only a cycle in which nothing fails.
    let cut = match latest.instant() == Some(Instant::Late) {
        true => withheld_by((&interrupted, opens), read, |_| None)
            .or_else(|| unsettled.clone().or_else(|| unrecorded(latest))),
        false => withheld((&interrupted, opens), Some(reused), read),
    };
    let missed: BTreeSet<u64> = reused.missed.iter().copied().collect();
    // An answer that counts fewer owed acts than its session's rows lowers no debt, at a recovery as at the
    // judged start.
    let cut = cut.or_else(|| lowered(&interrupted, read, &missed));
    let unjudged = |why: String| {
        format!(
            "the reuse of start {recovery} recorded a miss that its own check could not judge: {why}"
        )
    };
    // The refusal of a rule that withholds a result stands ahead of the error of the act in flight, as before.
    let flight = match in_flight(pattern, ledger, &interrupted) {
        Ok(flight) => flight,
        Err(why) => return Err(cut.map_or(why, unjudged)),
    };
    // The misses that the record names are charged by the rows that its pass could read, as its keys are
    // admitted by them: a row behind its first count, the invalidation of a later round among them, excuses
    // no miss that the pass read ahead of it.
    let seen = ahead(ledger, reused.pass[0]);
    let (failing, _) = misses(&seen, &binding(&interrupted, opens), &missed, flight);
    // PROVEN-MISS: a miss that fails here stands ahead of each refusal but those of the rules that place the
    // rows it was counted from. An acknowledged invalidation that left no row cuts only where no miss fails:
    // a miss of an owed fill that fails with the invalidation's key excused is a loss that the recovery read.
    let shown = match misplaced((&interrupted, opens), read, || None) {
        Some(_) => 0,
        None => failing,
    };
    match beside(shown, cut.or(unrowed)) {
        (Some(why), _) => Err(unjudged(why)),
        (None, named) => Ok((failing, named)),
    }
}

/// `unended` names the refusal of a command that refills in the tenure of a fill that did not end whole, where
/// it is one: `ledger` lacks an act of the pattern, and `session`, the session of the last start's open, wrote
/// an act of the pattern. `reuse` refills each key that hit, and the standing check refills a key that missed
/// behind a cold open that owes no warm one; each sends its refill ahead of the append of its row. An
/// acknowledged refill whose reply or row is lost then leaves one acknowledgment of that session and no row,
/// as an act of the pattern whose row a kill cost the ledger does, and the owner's record counts both alike.
/// So `reuse` and `check` each exit 2 ahead of their connection there, and no acknowledgment of that tenure
/// beyond the rows is a refill's.
fn unended(pattern: &Pattern, ledger: &Ledger, session: u64) -> Option<String> {
    let act = unwritten(pattern, ledger)?;
    let rows = pattern.steps().position(|step| step == act)?;
    let wrote = (ledger.lines.iter().take(rows)).any(|line| line.session == session);
    wrote.then(|| {
        format!(
            "the ledger lacks the {} of key {}, an act of the pattern, and session {session} of the last \
             start's open wrote an act of the pattern: no refill is sent in the tenure of a fill that did \
             not end whole",
            act.op.word(),
            act.key
        )
    })
}

/// `scanned` opens a separate descriptor so it can read the ledger while a [`Book`] holds the lock. The scan
/// preserves any unterminated ledger tail.
fn scanned(exercise: &Exercise) -> Result<Ledger, String> {
    let unread = |error: std::io::Error| format!("the ledger: {:?}", error.kind());
    let file = state::unfollowed(&exercise.base.state, LEDGER).map_err(unread)?;
    let file = file.ok_or("the cycle holds no ledger")?;
    if !file.metadata().map_err(unread)?.is_file() {
        return Err("the ledger is no regular file".to_owned());
    }
    let rows = std::io::BufReader::new(file);
    let header = exercise.header();
    let read = super::super::cell::ledger::streamed(rows, Some(&header), BOUNDS, &mut Vec::new());
    read.map(|read| read.ledger).map_err(refusal)
}

/// `unplaced` refuses a cycle in which a hold's record counts an acknowledged act that no record places. It
/// returns an error where three things hold together. `ledger` lacks an act of the pattern. The hold's record
/// of the pattern's writer, the interrupted start whose session wrote the pattern's last ledger row, names no
/// act in flight and counts more acknowledged acts than its session has rows. A record stands under the name
/// `cell-reuse.<ordinal>` or `cell-check.<ordinal>` at that start's own ordinal, whatever it reads, admitted
/// or refused: an entry whose kind cannot be read stands too. A `reuse` or a `check` that ran in that tenure
/// can have sent a refill that the owner acknowledged and whose reply or row was lost, as [`unended`] states
/// it, so the acknowledgment beyond the rows is a refill's or the pattern's next act's, and the count alone
/// tells neither. [`judged`] and [`unserved`] stand this refusal ahead of [`in_flight`] and of [`owing`]: on
/// that count `check` neither excuses a miss of the invalidation's key nor charges a miss of the fill's. In a
/// tenure that left neither record the count places the pattern's next act, and the second refusal reads it.
///
/// `unplaced` names as well the refusal of a cycle in which an acknowledged invalidation left no row, and
/// returns it as `Ok(Some(_))` for its caller to apply behind its judgment. It names it
/// where three things hold together of an interrupted start. Its session wrote the pattern's last ledger row,
/// or the ledger holds no row of the pattern and none of that session. Its record counts one acknowledged act
/// more than its session has rows, a hold's record and an answer to an ask alike, as a kill's cycle leaves
/// the answer of a fill that armed no instant. The first act of the pattern that the ledger lacks is an
/// invalidation, and the record is no hold's record that names that invalidation as in flight, by its word,
/// its key and its version. The act beyond the rows is then that invalidation, which the owner acknowledged
/// and whose row the
/// kill cost the ledger. An acknowledged invalidation binds a recovery wherever it lies, and it left the
/// ledger no row, so the standing rule on a hit reads nothing of it, and an act in flight only excuses a miss
/// of its key: a recovery that serves the version it covers would pass. So a cycle in which nothing fails is
/// no result. A failure that the cycle read stands ahead of that refusal: [`judged`] cuts with it only a
/// verdict that holds, and [`unserved`] only where no miss fails, so a miss of an owed fill still fails the
/// cycle with the invalidation's key excused. A session one row short whose lacking act is a fill is
/// admitted, and [`owing`]
/// charges the miss of its key. A hold's record that names the invalidation in flight is left to
/// [`in_flight`],
/// which excuses the miss beside as many acknowledged acts as rows and refuses every other count. An answer
/// to an ask that names it in flight and counts it as acknowledged too is refused here, since [`in_flight`]
/// holds that count for a hold alone; beside as many acknowledged acts as rows such an answer is admitted.
///
/// # Errors
///
/// `unplaced` returns an error that names the hold's start, its two counts and the record that stands. The
/// second refusal is no error of it: the text names the start, its record's count, its session's rows and
/// the invalidation's key.
pub(super) fn unplaced(
    dir: &Path,
    pattern: &Pattern,
    ledger: &Ledger,
    interrupted: &[Interrupted],
) -> Result<Option<String>, String> {
    let lacking = unwritten(pattern, ledger);
    let rows = lacking.and_then(|act| pattern.steps().position(|step| step == act));
    let last = rows.and_then(|rows| ledger.lines.get(rows.checked_sub(1)?));
    let writer = last.map(|line| line.session);
    // The second refusal: a session one row below its record's acknowledged acts, where the act that the
    // ledger lacks is an invalidation. A hold's record that names that invalidation in flight is left to
    // `in_flight`, which refuses it; an answer that names it in flight and counts it too is refused here.
    let unrowed = || {
        let gone = lacking.filter(|act| act.op == Op::Invalidate)?;
        interrupted.iter().find_map(|start| {
            let record = start.record.as_ref()?;
            let acted = |line: &&Line| Some(line.session) == start.session;
            let written = ledger.lines.iter().filter(acted).count() as u64;
            let wrote = match writer {
                Some(writer) => start.session == Some(writer),
                None => written == 0,
            };
            let flown = (record.in_flight.as_ref()).is_some_and(|flight| {
                flight.op == Op::Invalidate.word()
                    && (flight.key, flight.version) == (gone.key, gone.version)
            });
            let held = flown && record.ask.is_none();
            let named = match flown {
                true => "which that record names as in flight and counts as acknowledged too",
                false => "which that record does not name as in flight",
            };
            (wrote && record.acked == written + 1 && !held).then(|| {
                format!(
                    "the record of start {} counts {} acknowledged acts beside the {written} rows of its \
                     session, and the first act of the pattern that the ledger lacks is the invalidation \
                     of key {}, {named}: the owner acknowledged an \
                     invalidation that left no row, so no rule reads a hit of the version it covers",
                    start.ordinal, record.acked, gone.key
                )
            })
        })
    };
    let Some(writer) = writer else {
        return Ok(unrowed());
    };
    for start in interrupted {
        let hold = (start.record.as_ref()).filter(|record| record.ask.is_none());
        let idle = hold.filter(|hold| start.session == Some(writer) && hold.in_flight.is_none());
        let acted = |line: &&Line| line.session == writer;
        let written = ledger.lines.iter().filter(acted).count() as u64;
        let Some(hold) = idle.filter(|hold| hold.acked > written) else {
            continue;
        };
        let stands = |kind: &&str| {
            let entry = std::fs::symlink_metadata(dir.join(record_name(kind, start.ordinal)));
            !matches!(entry, Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        };
        if let Some(kind) = ["reuse", "check"].into_iter().find(stands) {
            return Err(format!(
                "the hold's record of start {} names no act in flight and counts {} acknowledged acts \
                 beside the {written} rows of its session, the ledger lacks an act of the pattern, and \
                 {} stands: a refill of that tenure whose row was lost is counted as an act of the \
                 pattern is, so the count places no act",
                start.ordinal,
                hold.acked,
                record_name(kind, start.ordinal)
            ));
        }
    }
    Ok(unrowed())
}

/// The shape of the cycle's stream as `ledger` holds the pattern's acts.
fn stream_of(pattern: &Pattern, ledger: &Ledger) -> Stream {
    let acts = pattern.steps().count() as u64;
    let lacking = unwritten(pattern, ledger);
    let written = lacking.and_then(|act| pattern.steps().position(|step| step == act));
    Stream {
        acts,
        refilled: instants::refilled(pattern),
        written: written.map_or(acts, |written| written as u64),
    }
}

/// The count of acknowledged acts that the record of `start` states as owed: 0 where its owner left none.
fn owed(start: &Interrupted) -> u64 {
    start.record.as_ref().map_or(0, |record| record.owed)
}

/// The sessions whose rows bind a recovery behind `interrupted`, as [`misses`] takes them: each interrupted
/// start's with its record's `owed`, and with `u64::MAX` that of each start of `opens` below the latest
/// interrupted one that is no interrupted start, whose tenure ended in a clean stop.
fn binding(interrupted: &[Interrupted], opens: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let latest = interrupted.last().map_or(0, |start| start.ordinal);
    let stopped = opens.iter().filter(|(ordinal, _)| {
        *ordinal < latest && interrupted.iter().all(|start| start.ordinal != *ordinal)
    });
    (interrupted.iter())
        .filter_map(|start| Some((start.session?, owed(start))))
        .chain(stopped.map(|&(_, session)| (session, u64::MAX)))
        .collect()
}

/// `judged` judges the cycle behind the standing check's verdict, which `printed` holds as that check printed
/// it and `handed` as that check handed its report, for `read`, the start that check judged, with `reads`: the
/// keys whose first read by that check missed and the session of its first reply; and with `ledger`, the ledger
/// that check judged, which [`checking`] keeps with the lock that check read it under, and `rows`, the count
/// of its rows that the standing check read ahead of its own refills. `judged` opens the
/// ledger no second time: its one look at the ledger's file, [`ledger_named`], reads the presence of the
/// ledger's name alone, and no byte of whatever stands under it. It publishes nothing:
/// [`checking`] publishes the report it returns.
///
/// It returns `None` where the cycle's last start stands behind no interruption (no earlier accepted open, or
/// one whose tenure ended in a clean stop), was given no instant, and the listing of the cycle's reuse records
/// and each record of them reads and none of them names a hit
/// with other bytes or carries a miss that fails a standing verdict that holds. Else it reads the records of
/// every interrupted start of the cycle, the reuse record of
/// every recovery of the cycle, the ledger and the standing check's report, and returns the report
/// `cell-check.<ordinal>` as [`ruled`] returns it, with the `RESULT` object and the `CLOCK` text to
/// print.
///
/// A hit with other bytes in the reuse record of any recovery of the cycle, as [`changed`] reads those records,
/// fails the cycle with `check:1`: `judged` takes the standing verdict as a failure of rule 1 then, whatever
/// that verdict reads, so the hit stands wherever a standing `check:1` stands, ahead of every rule of [`ruled`]
/// that withholds a result and of each refusal below. A listing of the reuse records that fails is a refusal
/// of the judgment, and so is a record of them whose evidence [`changed`] could not read, one that cannot be
/// read or is no record of its kind among them, where no other record proves such a hit. `judged` reads those
/// records ahead of its `None` too: a last start that stands behind no
/// interruption and was given no instant has no interrupted start for [`ruled`] to judge, so beside such a hit
/// that absence is the refusal the failure stands ahead of. A listing that fails, and a record that was not
/// read, is a refusal there as well:
/// the start keeps its `None` only where the listing and each record read and none names a hit, and the error is
/// handed on, so a hit that a record behind a failed listing or an unread record names is not passed through
/// unread.
///
/// Behind a refused open of the judged start the standing check reads through the owner that still listens,
/// and its verdict names the open ahead of its rules on a hit's bytes, for every event but `return`, so a scan
/// that finished there fails on no hit. Behind `late`, as [`behind_late`] reads it, `judged` holds the hits
/// that the [`Tap`] kept of that scan to those two rules, as [`misserved`] reads them: it takes the standing
/// verdict as a failure of rule 1 where a hit holds other bytes, the intact bytes of a superseded version
/// among them, and as a failure of rule 2 where no hit fails on its bytes and one came at a version that the
/// ledger's last invalidation of its key covers. The failure stands wherever a standing `check:1` or `check:2`
/// stands, and the report names the keys in `other` and `invalidated`, as the report of [`unfinished`] does.
/// Behind a refused open with no such hit the verdict stays as the standing check printed it and the report
/// states neither member, and behind an accepted open `judged` reads none of those hits: the standing check's
/// own rules judged them. Where [`behind_late`] refuses a record that it reads, `judged` cannot tell whether
/// the start behind the refused open was armed with `late`: it holds the tap's hits to neither rule, states
/// neither member, tells the refusal once on the error stream, and judges the cycle as it judges one behind an
/// accepted open, so the refusal hides no failure that a reuse record carries or that the standing check
/// printed.
///
/// A miss that the reuse record of an earlier recovery names is carried to this judgment, as [`changed`] counts
/// the carried misses that fail at the recovery that read them. A miss that the record of the judged start's
/// checks names ([`Missed`]) is carried the same way where the start stands behind no interrupted start,
/// as [`recorded_alone`] reads those that fail there, and a key that the start's reuse record charges too
/// counts once; behind an interrupted start [`ruled`] judges that
/// record's keys. A key of that record that [`recorded_alone`] cannot place withholds a standing verdict that
/// holds and no other: a failure that the standing check read by itself, `check:3` among them, stands with
/// the record named under `refused`, and so does a carried miss. A reuse record that [`changed`] cannot place
/// withholds `check:3` too. `judged` reads the record ahead of each return that hands the standing verdict on, and a
/// record that does not read, one of another launch among them, withholds the result there. Where the count
/// of the carried misses is above 0 and the standing
/// verdict holds, `judged` takes the verdict as `check:missed-fill`, and the report states the count in a
/// member `missed_carried` beside that verdict, which no report states otherwise. That failure stands ahead
/// of each refusal of the judged start, behind an interrupted start and behind none, as the two standing
/// failures below do: the miss was judged
/// against the records of the recovery that read it and needs none of the judged start's. Where a rule of
/// [`ruled`] withholds the result, or the judgment is refused ahead of those rules, `judged` keeps the
/// verdict as it took it and states the refusal in the report's member `refused`, and behind it what
/// [`changed`] could not read beside the miss (PROVEN-MISS). A standing failure
/// stays as it reads, so a judged start behind no interrupted start whose standing verdict fails keeps its
/// `None` beside a carried miss, unless [`changed`] names a record that it could not read beside that miss:
/// the report then names it. The judgment looks the ledger's name up once, as [`ledger_named`] reads it,
/// by the first reuse record that names a key
/// with other bytes or, behind an interrupted start, carries a miss, or else where the rules behind an
/// interruption read the ledger: a start that
/// keeps its `None` beside no such record looks no name up.
///
/// A standing failure of rule 1 or of rule 2 of the judged start, as [`stood`] reads the printed `RESULT`,
/// stands ahead of each refusal of the judgment behind the start's attribution: the refusal of an interrupted
/// start's record or of an open record of the history, a last start that stands behind no interrupted start
/// and was given an instant or stands beside such a hit, the refusal of the reuse record, and a ledger that
/// has left its name, as [`ledger_named`] reads it. Both rules read the standing check's own reads against the
/// ledger as that check held it,
/// so the failure needs none of the refused records. `judged` then leaves the report its `result`, states the
/// refusal in the report's member `refused`, tells it, and returns the standing `RESULT` and `CLOCK`. Four
/// paths write that member: this one; the paths that keep a counted miss beside a refusal, here and in
/// [`ruled`] (PROVEN-MISS); and
/// [`Taken::ruled`] where none of them did, which can stand beside a null `result` where that ruling withholds
/// the verdict. So a reader of the report
/// takes it as optional; a report that this function keeps behind an outer refusal holds the standing
/// check's members and none of the counts that [`ruled`] writes. The start is attributed where it is the cycle's
/// last start under its open's session, the standing check printed both lines, and the standing report is the
/// start's own, as [`reported`] reads it; a refusal of one of these, and of the workload or the last open,
/// stands whatever the standing verdict reads.
///
/// A failed [`Verdict`] carries [`ruled`]'s reason, beside the report that states it under `no_result`.
///
/// A pass of `reuse` that left a reservation beside no reuse record at a start up to the judged one
/// is read by [`cut_short`]: it withholds the result as a reuse record that does not read does, behind an
/// interrupted start and behind none, and a failure that stands without it stands beside it. Behind an
/// interruption a settle record of the start that the judged start stands behind, an armed record of
/// the judged start, and the record of that start's checks, that does not read withholds the result in the
/// same way: it ends no history ahead of
/// the rules' count, so a miss that the rules counted stands beside it. A hit with other bytes that
/// [`ruled`] finds in the judged start's own record stands beside each such refusal too, a listing of the
/// reuse records that does not read among them: the record was read, and the hit needs no other one.
///
/// Where `judged` refuses the cycle ahead of the rules on a miss and a filled key missed at the standing
/// check's first read, it returns the standing report with a null `result`, the refusal under `no_result`
/// with the count of those keys behind it ([`unattributed`]) and the keys under `missed_unattributed`, in
/// the place of an outer `Err`: [`checking`] publishes that report and exits 1 as behind the outer `Err`.
///
/// # Errors
///
/// `judged` returns an outer `Err`, with no report, in the following cases: that its own selection of the last
/// start read another start record than the one of the digest `launch`, which the standing check handed
/// over, so that the judged start is unknown ([`Unjudged`]); that the cycle's last start is
/// another than `read`, or answered under another session than its accepted open names (behind a refused open
/// the standing check adopts an owner, whose session is not compared); where it reads the standing report
/// (every path but the `None` above, which hands the report's text through behind [`read_start`]'s check of
/// its name and ordinal alone), that the standing report is not the
/// judged start's own, as [`reported`] reads it; and, where the standing verdict is no failure of
/// rule 1 or of rule 2, no reuse record of the cycle names a hit with other bytes, no miss that the rules
/// counted stands (PROVEN-MISS) and no filled key missed at the standing check's first read, that the last start was
/// given an instant and stands behind no interrupted start, or the refusal of a record or of a ledger that has
/// left its name, the
/// failed listing of the reuse records and a reuse record whose evidence was not read among them, also for a
/// last start that stands behind no interrupted start, the refusal of a record of the start's checks that
/// stands and does not read ([`Missed::read`]), and the error of [`in_flight`] for a hold's record that
/// names another act in flight than the pattern's first act with no ledger row, with the error of [`unplaced`]
/// ahead of it: a hold's record that counts more acknowledged acts than its session's rows, with no act in
/// flight, beside a reuse record or a check report of its tenure and a ledger that lacks an act of the
/// pattern. Behind those rules a verdict that holds is no result where a record counts one acknowledged act
/// more than its session's rows and the act that the ledger lacks is an invalidation, as [`unplaced`] names
/// it: the report then states that refusal under `no_result`. A
/// carried miss that fails stands ahead of those refusals too, behind an interrupted start and behind none. A refusal of a record that
/// [`behind_late`] reads behind a refused open is no error of `judged` by itself: the history's own read of
/// that record returns it, behind the two standing failures and a carried hit.
pub(super) fn judged(
    exercise: &Exercise,
    (read, launch): (u64, &str),
    reads: &Reads,
    (handed, printed): (&Handed, &str),
    (ledger, rows): (&Ledger, usize),
) -> Result<Option<(Value, Verdict)>, Unjudged> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let missed = &reads.missed;
    let workload = exercise.snapshot()?;
    let (pattern, _) = exercise.shaped(&workload, None)?;
    let (last, opening, selected, _) = commands::selected(exercise, &workload)?;
    let accepted = matches!(opening.open, Opened::Warm | Opened::Cold);
    let answered = reads.session.is_some() && reads.session != opening.session;
    let another = read != last || (accepted && answered);
    if another {
        let why = format!(
            "start {last} is another start than start {read}, which the standing check read"
        );
        return Err(why.into());
    }
    // The judgment's own selection read the judged start's record once more. Where it is another record
    // than the one that the standing check handed over, nobody knows whose answers the standing check read.
    if selected.launch != launch {
        return Err(Unjudged {
            relaunched: true,
            why: format!(
                "the record of start {last} at the judgment is another than the one that the standing \
                 check selected"
            ),
        });
    }
    let halved = |start: &Interrupted| start.halved(exercise.keys);
    let interruptions = Interrupted::all(dir, base, (last, &opening))
        .and_then(|all| all.iter().try_for_each(halved).map(|()| all));
    // The start that the judged start stands behind takes its settle record, which stands only
    // behind a start that was armed with `late`. A settle record that does not read is a refusal beside
    // what the rules count, and ends no history ahead of that count.
    let (interruptions, unsettled) = match interruptions {
        Ok(mut all) => {
            let settled = all.pop().map(|latest| latest.with_settle(dir, base));
            let refusal = settled.and_then(|(latest, refusal)| {
                all.push(latest);
                refusal
            });
            (Ok(all), refusal)
        }
        Err(why) => (Err(why), None),
    };
    let held = Held {
        exercise,
        ledger,
        loaded: sha256_of(&workload),
        named: std::cell::OnceCell::new(),
    };
    let met = changed(&held, &pattern, (last, true));
    // A pass of `reuse` that left a reservation beside no reuse record withholds the result at
    // whichever start up to the judged one it ran. A listing of the reservations that fails is a refusal as
    // well.
    let cut = cut_short(dir, last).unwrap_or_else(Some);
    // The judged start stands behind no interrupted start.
    let lone = matches!(&interruptions, Ok(all) if all.is_empty());
    // The keys that a standing check of the judged start missed, this check's among them, each with the count
    // of the ledger's rows at its latest miss. Behind a refused open the standing check refills no key and
    // writes no record.
    let earlier = match opening.session.filter(|_| accepted) {
        Some(session) => Missed::read(exercise, (last, launch), session)
            .and_then(|keys| Missed::placed(&keys, ledger, last).map(|()| keys)),
        None => Ok(BTreeMap::new()),
    };
    // Behind no interrupted start the rules of `ruled` judge no miss, and the tenure owes its own fills: the
    // recorded keys whose miss fails by that rule and beside them what it cannot place, or what withheld
    // them, the record that does not read among it.
    let alone = match (&earlier, opening.session, lone) {
        (Ok(keys), Some(session), true) => recorded_alone(&held, &pattern, (last, session), keys),
        (Err(why), _, true) => Err(why.clone()),
        _ => Ok((BTreeSet::new(), None)),
    };
    let unclear = alone.as_ref().ok();
    let unclear = unclear.and_then(|(_, unclear)| unclear.as_ref());
    // The count of the carried misses that fail this verdict: those `changed` counts and those of the record
    // of the start's checks that fail behind no interrupted start, where the standing check printed a verdict
    // that holds. A standing failure stays as it reads, and beside a hit with other bytes the count is 0.
    // `proven` is that count whatever the standing verdict reads, and `unread` names beside it what `changed`
    // could not read and what the record of the start's checks left unread or unplaced.
    let (unserved, own, unread) = match &met {
        Ok(Carried::Misses(unserved, own, unread)) => (*unserved, own.clone(), unread.as_ref()),
        Ok(Carried::Hit) => (0, BTreeSet::new(), None),
        Err(why) => (0, BTreeSet::new(), Some(why)),
    };
    // A key that the judged start's reuse record and the record of its checks both name is one miss.
    let recorded = |(failing, _): &(BTreeSet<u64>, _)| failing.difference(&own).count() as u64;
    let proven = unserved + alone.as_ref().map_or(0, recorded);
    let unread: Vec<&String> = match proven {
        0 => Vec::new(),
        _ => [unread, unclear, alone.as_ref().err()]
            .into_iter()
            .flatten()
            .collect(),
    };
    let holds = || {
        let result = line_of(printed, "RESULT");
        let result =
            result.and_then(|result| serde_json::from_str::<Value>(result.trim_end()).ok());
        result.is_some_and(|result| result["ok"].as_bool() == Some(true))
    };
    let carried = match proven > 0 && !matches!(&met, Ok(Carried::Hit)) && holds() {
        true => proven,
        false => 0,
    };
    // A pass that the judged start states needs its armed word, and a start behind an interruption arms none.
    let armed = Armed::read(dir, base, last).and_then(|armed| {
        let passed = Record::read(dir, base, last)?.is_some_and(|record| record.pass.is_some());
        match passed && (armed.is_none() || !lone) {
            true => Err(format!("start {last} states a pass that no word armed")),
            false => Ok(armed),
        }
    });
    // Behind an interruption an armed record of the judged start that does not read, and a pass of its
    // record that no word armed, is a refusal beside what the rules count: the rules read neither record of
    // the judged start, so it ends no history ahead of that count.
    let mut unarmed = None;
    let history = match interruptions {
        Ok(interrupted) if interrupted.is_empty() => match (armed, &met) {
            // A start of the cycle that holds a mark of `late` does not agree with a judged start that was
            // given no instant and stands behind no interrupted start: such a cycle is no result.
            (Ok(None), Ok(Carried::Misses(..))) if carried == 0 && unread.is_empty() => {
                // The record of the start's checks is read ahead of each return that hands the standing
                // verdict on: one that does not read withholds the result here as behind an interruption, and
                // one that names a key it cannot place withholds a verdict that holds.
                match (cut.clone(), late_marked(dir, base, last), alone.clone()) {
                    (Some(cut), ..) => Err(cut),
                    (None, Ok(None), Err(why) | Ok((_, Some(why)))) => Err(why),
                    (None, Ok(None), Ok(_)) => return Ok(None),
                    (None, Ok(Some(marked)), _) => Err(marked),
                    (None, Err(why), _) => Err(why),
                }
            }
            (Ok(None), Ok(Carried::Hit)) => Err(format!(
                "start {last} stands behind no interrupted start, and the reuse record of a recovery of \
                 the cycle names a hit with other bytes"
            )),
            (Ok(None), Ok(Carried::Misses(..))) => Err(format!(
                "start {last} stands behind no interrupted start, and a reuse record of the cycle or the \
                 record of the start's checks names a miss of a fill that its tenure owed"
            )),
            // The reuse records could not be listed, or the evidence of one of them was not read: a hit that
            // one of them names is not read.
            (Ok(None), Err(unlisted)) => Err(unlisted.clone()),
            (Ok(Some(armed)), _) => Err(format!(
                "start {last} was given {} and stands behind no interrupted start",
                armed.instant.word()
            )),
            (Err(why), _) => Err(why),
        },
        history => {
            unarmed = armed.err();
            history
        }
    };
    // Behind a refused open the standing verdict names the open ahead of its rules on a hit's bytes, so a scan
    // that finished there fails on no hit that the tap kept. Behind `late` those hits are held to the two
    // rules here, as `unfinished` holds the hits of a scan that did not finish. A refusal of the lookup gives
    // no ruling of those hits and hides no other judgment: they are held to neither rule, and the refusal is
    // told once, so that a reader sees that they were not.
    let served = match opening.open {
        Opened::Refused => behind_late(dir, base, last)
            .map(|late| late.then(|| misserved(reads, &pattern, ledger, exercise.peer.is_none()))),
        Opened::Warm | Opened::Cold => Ok(None),
    };
    let served = served.unwrap_or_else(|why| {
        told(format_args!(
            "the hits that the standing check read behind the refused open of start {last} are held to \
             no rule on a hit's bytes: {why}"
        ));
        None
    });
    // The standing verdict of the attributed start: the printed `RESULT` and `CLOCK`, and the start's own report.
    // Beside a hit with other bytes in a reuse record of the cycle the verdict is taken as a failure of rule 1,
    // and so it is beside such a hit that the tap kept behind a refused open; a hit at an invalidated version
    // that the tap kept there makes it a failure of rule 2 where no hit fails on its bytes.
    // Beside a miss that an earlier recovery's reuse record carries and that fails there, a verdict that holds is
    // taken as a missed fill.
    let standing = || -> Result<(Value, String, Value), String> {
        let (mut result, clock, report) = left(exercise, last, (handed, printed))?;
        let (other, removed) = served.clone().unwrap_or_default();
        let rule = match &met {
            Ok(Carried::Hit) => Some("check:1"),
            _ if !other.is_empty() => Some("check:1"),
            _ if !removed.is_empty() => Some("check:2"),
            _ if carried > 0 => Some("check:missed-fill"),
            _ => None,
        };
        if let Some(rule) = rule {
            super::check::failed_as(&mut result, rule);
        }
        Ok((result, clock, report))
    };
    let ruling = history.and_then(|interrupted| {
        let (result, clock, report) = standing()?;
        // `reuse` publishes its record behind an accepted open alone, one that reads warm or cold under a
        // session, as [`accepted_opens`] lists them: a record at a judged start whose open is no such open is
        // no record of a `reuse` of the cycle, and is passed over ahead of its read.
        let reused: Result<Option<Reused>, String> = match accepted && opening.session.is_some() {
            true => Reused::read(exercise, last),
            false => Ok(None),
        };
        // A reuse record of the cycle whose evidence `changed` could not read, and the judged start's own
        // record that does not read, count for no rule. The refusal stands ahead of each one below, as
        // before, unless these rules prove a miss without the record (PROVEN-MISS).
        let (reused, illegible) = match (met.clone().err(), reused) {
            (Some(unread), reused) => (reused.ok().flatten(), Some(unread)),
            (None, Ok(reused)) => (reused, None),
            (None, Err(why)) => (None, Some(why)),
        };
        // The keys that a standing check of the judged start missed, as they were read above, and none of them
        // where their record does not read.
        let (earlier, unkept) = match earlier.clone() {
            Ok(keys) => (keys, None),
            Err(why) => (BTreeMap::new(), Some(why)),
        };
        // A pass that was cut withholds the result as a record that does not read does, and so do an armed
        // record of the judged start, a settle record and the record of the missed keys that do not read.
        // Each of them is named: a second reason joins the first, and none hides another.
        let (cut, unarmed) = (cut.clone(), unarmed.clone());
        let reasons = [illegible, cut, unarmed, unsettled.clone(), unkept];
        let reasons: Vec<String> = reasons.into_iter().flatten().collect();
        let illegible = (!reasons.is_empty()).then(|| reasons.join("; "));
        let first = |why: String| illegible.clone().unwrap_or(why);
        let ledger = held.ledger().map_err(first)?;
        let unrowed = unplaced(dir, &pattern, ledger, &interrupted).map_err(first)?;
        let flight = in_flight(&pattern, ledger, &interrupted).map_err(first)?;
        let lacking = flight
            .map(|(rows, key)| Lacking::Flight(rows, key))
            .or_else(|| owing(&pattern, ledger, &interrupted).map(Lacking::Owed));
        // The standing check hands the ledger with one row behind each refill that its owner
        // acknowledged, as its last rows. `ruled` reads the ledger as it stood ahead of them, so that no row
        // of that check backs a refill of a pass: they stand under the judged
        // start's session, whose rows no other rule of `ruled` reads. Behind a refused open the standing
        // check sends no refill, and the ledger stays whole.
        let mut passed = ledger.clone();
        passed.lines.truncate(rows);
        let read = (&passed, stream_of(&pattern, ledger), lacking);
        let opens = accepted_opens(dir, base, last).map_err(first)?;
        let taken = result.clone();
        let (mut report, verdict) = ruled(
            (&interrupted, &opens),
            reused.as_ref(),
            read,
            (missed, &earlier),
            (result, report),
        );
        // The record that did not read: its refusal stands unless `ruled` counted a miss that fails without
        // it, or found a failure of rule 1 or of rule 2 that the standing verdict did not read, a hit with
        // other bytes in the judged start's own record, which needs no other record and no listing. A
        // standing failure of rule 1 or of rule 2 is kept beside the refusal below, as before.
        let found = |result: &Value| stood(result).is_some() && stood(&taken).is_none();
        let shown = match &verdict {
            Ok(result) if found(result) => 1,
            Ok(result) if stood(result).is_none() => report["missed_failing"].as_u64().unwrap_or(0),
            _ => 0,
        };
        match beside(shown, illegible) {
            (Some(why), _) => return Err(why),
            (None, Some(named)) => {
                // A settle record that does not read is named by its own refusal. The words of the late
                // rules on a start that no settle record stands for say more than this check read of it:
                // where they are what `ruled` named beside the miss, they leave. Their words on an owner that
                // left no record stay, since no settle record gives them.
                let recorded = interrupted.last().filter(|start| start.record.is_some());
                let absent = recorded.and_then(unrecorded);
                if unsettled.is_some()
                    && absent.is_some()
                    && absent.as_deref() == report["refused"].as_str()
                    && let Some(members) = report.as_object_mut()
                {
                    members.remove("refused");
                }
                refused_too(&mut report, &named);
            }
            (None, None) => {}
        }
        // An acknowledged invalidation that left no row cuts a cycle in which nothing fails. A failure that
        // the cycle read stands ahead of it: a miss of an owed fill fails with the invalidation's key excused.
        let (report, verdict) = match (unrowed, verdict) {
            (Some(why), Ok(result)) if result["ok"].as_bool() == Some(true) => {
                let mut report = report;
                (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
                (report, Err(why))
            }
            // A failure stands ahead of that refusal, and the report names the refusal beside it.
            (Some(why), Ok(result)) => {
                let mut report = report;
                refused_too(&mut report, &why);
                (report, Ok(result))
            }
            (_, verdict) => (report, verdict),
        };
        let pointed =
            (interrupted.last()).and_then(|latest| Some((latest, latest.instant()?.point()?)));
        let (report, verdict) = match pointed {
            None => (report, verdict),
            Some((latest, point)) => {
                let met = super::point::met(dir, (base, last), (latest.ordinal, point));
                let filled = domain_ahead(ledger, reused.as_ref().map_or(0, |own| own.pass[0]));
                let own = admitted(latest, reused.as_ref(), Some(&filled));
                let judged = |line: &&Line| Some(line.session) == opening.session;
                let refills = ledger.lines.iter().filter(judged).count() as u64;
                let removal = [State::InvalidationWrite, State::InvalidationLanded];
                let described =
                    |met: &super::point::Met| invalidated(&pattern, ledger, reads, &met.removed);
                let invalidated = (met.as_ref().ok()).filter(|_| removal.contains(&point));
                let invalidated = invalidated.map(described);
                super::point::ruled(
                    (latest.ordinal, point, met),
                    &opening,
                    (own.ok().flatten(), refills),
                    invalidated,
                    (report, verdict),
                )
            }
        };
        // PROVEN-MISS: a miss that an earlier recovery's record carries was judged by that recovery's records,
        // and stands ahead of each rule that withheld the result here, beside the standing verdict as
        // `standing` took it.
        let (mut report, verdict) = match verdict {
            Err(why) if proven > 0 => {
                let mut report = report;
                (report["result"], report["no_result"]) = (taken.clone(), Value::Null);
                refused_too(&mut report, &why);
                (report, Ok(taken))
            }
            verdict => (report, verdict),
        };
        for unread in &unread {
            refused_too(&mut report, unread);
        }
        Ok((report, verdict, clock))
    });
    let (mut report, verdict, clock) = match ruling {
        Ok(ruling) => ruling,
        Err(why) => {
            // A carried miss that fails stands ahead of the refusal, as the two standing failures do: it was
            // judged at the recovery that read it. A recorded key that cannot be placed hides no failure that
            // the standing check read.
            let undated = unclear == Some(&why);
            let kept = |result: &Value| {
                let failed = result["ok"].as_bool() == Some(false);
                stood(result).is_some() || proven > 0 || (undated && failed)
            };
            let failed = standing().ok().filter(|(result, ..)| kept(result));
            let Some((result, clock, mut report)) = failed else {
                // A cycle that is refused ahead of the rules on a miss is not silent about the filled keys
                // that missed at the standing check's first read: the refusal counts them and the report,
                // the standing one with no result, lists them.
                let filled = filled(ledger).into_iter().map(|(key, _)| key);
                let adrift: Vec<u64> = filled.filter(|key| missed.contains(key)).collect();
                let report = reported(exercise, last, handed)
                    .ok()
                    .filter(|_| !adrift.is_empty());
                let Some(mut report) = report else {
                    return Err(why.into());
                };
                let why = unattributed(why, &adrift);
                (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
                report["missed_unattributed"] = json!(adrift);
                return Ok(Some((report, Err(why))));
            };
            told(format_args!("{why}"));
            (report["result"], report["no_result"]) = (result.clone(), Value::Null);
            // A pass that was cut, and what was not read beside the miss, each join a refusal that stands ahead
            // of them and does not name them.
            report["refused"] = why.as_str().into();
            for hidden in cut.iter().chain(unread) {
                if !why.contains(hidden.as_str()) {
                    refused_too(&mut report, hidden);
                }
            }
            (report, Ok(result), clock)
        }
    };
    // The count is stated beside the verdict that it gave and beside no other: a rule of `ruled` that withholds
    // the result stands ahead of the carried miss, and the report of that cycle states none.
    let by_miss = |result: &Value| result["reason_code"].as_str() == Some("check:missed-fill");
    if carried > 0 && verdict.as_ref().is_ok_and(by_miss) {
        report["missed_carried"] = carried.into();
    }
    // The report names the keys of the hits that the tap kept behind a refused open and that fail a rule, as
    // the report of a scan that did not finish names them.
    if let Some((other, removed)) = &served
        && (!other.is_empty() || !removed.is_empty())
    {
        (report["other"], report["invalidated"]) = (json!(other), json!(removed));
    }
    Ok(Some((report, verdict.map(|result| (result, clock)))))
}

fn invalidated(
    pattern: &Pattern,
    ledger: &Ledger,
    reads: &Reads,
    removed: &[Removed],
) -> Vec<super::point::Invalidated> {
    let lacking = unwritten(pattern, ledger)
        .and_then(|lacking| pattern.steps().position(|step| step == lacking));
    let described = |removal: &Removed| {
        let named = |key: u64| hex(&key_bytes(key)) == removal.key;
        let key = pattern.steps().map(|act| act.key).find(|key| named(*key));
        let asked: Vec<usize> = (pattern.steps().enumerate())
            .filter(|(_, act)| act.op == Op::Invalidate && named(act.key))
            .filter(|(_, act)| removal.version <= act.version)
            .map(|(at, _)| at)
            .collect();
        let ahead = |within: bool| {
            let reached = |at: &usize| {
                lacking.is_none_or(|lacking| *at < lacking || within && *at == lacking)
            };
            asked.iter().any(reached)
        };
        let read = |key: &u64| (reads.missed.contains(key), reads.hit.contains(key));
        let answer = match key.as_ref().map(read) {
            Some((true, _)) => Some("miss"),
            Some((false, true)) => Some("hit"),
            Some((false, false)) | None => None,
        };
        super::point::Invalidated {
            key,
            named: removal.key.clone(),
            version: removal.version,
            sent: ahead(true),
            acknowledged: ahead(false),
            answer,
        }
    };
    removed.iter().map(described).collect()
}

/// `ledger_named` refuses a cycle whose ledger has left its name in `dir`: the crash's rules judge the ledger
/// that the standing check held, and a cycle with no entry under the ledger's name is one they do not judge.
/// `ledger_named` looks the name up once and opens nothing; an entry that took the name behind the standing
/// check's read is not read.
///
/// # Errors
///
/// `the cycle holds no ledger` where no entry stands under the name, and the kind of every other error of
/// the lookup.
pub(crate) fn ledger_named(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir.join(LEDGER)) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err("the cycle holds no ledger".to_owned())
        }
        Err(error) => Err(format!("the ledger: {:?}", error.kind())),
    }
}

/// `withheld` names the rule that withholds a result for a cycle behind `interrupted`, where one does, in the
/// order [`ruled`] holds them: an interrupted start that opened under the session of another interrupted start
/// or of another start of `opens`; a ledger row under a session that no start of `opens` names, as [`unbound`]
/// reads the rows; any interrupted start that was armed at an instant of the pass, since the rules read a parked
/// owner and an owner that holds its pass serves on behind its record; what [`unreached`] names for the latest
/// interrupted start and `reused`, its reuse record;
/// an interrupted session that holds ledger rows and whose owner left no record; and an interrupted session
/// whose rows cannot be placed against its record's acknowledged acts. The doc of [`ruled`] states each rule.
/// [`ruled`] holds the judged start to them, and [`unserved`] holds an earlier recovery to them ahead of its
/// judgment of the misses that recovery's reuse recorded. It names none for an empty `interrupted`.
///
/// The final rule selects a cleanly stopped start below the latest interrupted start if it opened under the
/// same session as another start in `opens`. [`binding`] takes every row of that session.
fn withheld(
    (interrupted, opens): (&[Interrupted], &[(u64, u64)]),
    reused: Option<&Reused>,
    (ledger, stream): (&Ledger, Stream),
) -> Option<String> {
    let event = |latest: &Interrupted| unreached(latest, reused, stream, ledger, opens);
    withheld_by((interrupted, opens), (ledger, stream), event)
}

/// `withheld_by` is [`withheld`] with the event's rule handed in: it names the rules on the cycle's records in
/// [`withheld`]'s order and asks `event`, with the latest interrupted start, in the place where [`withheld`]
/// asks [`unreached`]. The late order of [`ruled`] asks the event's rules last, behind its own judgments, so it
/// hands a rule that names nothing and takes the rules on the records alone: a rule on the records that joins
/// them here withholds a late cycle as it withholds every other.
fn withheld_by(
    (interrupted, opens): (&[Interrupted], &[(u64, u64)]),
    (ledger, stream): (&Ledger, Stream),
    event: impl FnOnce(&Interrupted) -> Option<String>,
) -> Option<String> {
    let latest = interrupted.last()?;
    let unrecorded = || {
        let silent = interrupted.iter().find(|start| {
            let acted = |line: &Line| Some(line.session) == start.session;
            let pointed = start.ordinal == latest.ordinal
                && (start.instant()).is_some_and(|instant| instant.point().is_some());
            start.record.is_none() && !pointed && ledger.lines.iter().any(acted)
        });
        silent.map(|start| {
            let ordinal = start.ordinal;
            format!(
                "the owner of start {ordinal} acknowledged acts and left no record of what it owes"
            )
        })
    };
    let between = || event(latest).or_else(unrecorded);
    misplaced((interrupted, opens), (ledger, stream), between)
}

/// `misplaced` names the rules of [`withheld_by`] that place the ledger's rows, in that function's order: two
/// starts under one session, a row under a session that no start of `opens` names, an interrupted start at
/// an instant of the capture pass, behind which the owner served on past its record, an interrupted
/// session's rows that cannot be placed against its record's acknowledged acts, and a clean start that shares
/// its session. It asks `between` where [`withheld_by`] asks its event's rule and the rule on an interrupted
/// session that left no record. [`misses`] counts a miss from the rows that these rules place, so where one
/// of them names a reason the count shows no miss, and a caller that asks them alone hands a `between` that
/// names nothing (PROVEN-MISS).
fn misplaced(
    (interrupted, opens): (&[Interrupted], &[(u64, u64)]),
    (ledger, stream): (&Ledger, Stream),
    between: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let latest = interrupted.last()?;
    let doubled = interrupted.iter().enumerate().find_map(|(at, start)| {
        let session = start.session?;
        let earlier = interrupted[..at].iter();
        let earlier = earlier.filter_map(|twin| Some((twin.ordinal, twin.session?)));
        let mut twins = earlier.chain(opens.iter().copied());
        let (twin, _) =
            twins.find(|&(ordinal, twin)| ordinal != start.ordinal && twin == session)?;
        let (first, second) = (twin.min(start.ordinal), twin.max(start.ordinal));
        Some(format!(
            "starts {first} and {second} opened under one session {session}, so that session's ledger rows \
             are placed against neither start's record"
        ))
    });
    let short = || {
        interrupted.iter().find_map(|start| {
            let record = start.record.as_ref()?;
            let acked = record.acked;
            let acted = |(_, line): &(u64, &Line)| Some(line.session) == start.session;
            let rows = (0..).zip(&ledger.lines).filter(acted);
            let (acts, behind) = rows.fold((0_u64, 0_u64), |(acts, behind), (at, _)| {
                match at < stream.written {
                    true => (acts + 1, behind),
                    false => (acts, behind + 1),
                }
            });
            let rounds = (start.armed.as_ref()).and_then(|armed| armed.rounds);
            // The fill owns the session's rows among the pattern's acts that the ledger holds, followed, behind
            // a pattern that this session wrote whole, by at most `streamed` refills of the fill's stream: a
            // fill streams only behind a ledger whose every pattern row stands under its own session. A row of
            // the session past those belongs to a later command.
            let whole = acts == stream.acts;
            let streamed = match whole {
                true => rounds.unwrap_or(0).saturating_mul(stream.refilled),
                false => 0,
            };
            let (rows, ordinal) = (acts + behind, start.ordinal);
            let held = format!("the ledger holds {rows} rows of the session of start {ordinal}");
            if record.ask.is_none() && rows > acked {
                return Some(format!(
                    "{held}, more than the {acked} acts that its owner acknowledged ahead of its hold"
                ));
            }
            match (rows + 1).cmp(&acked) {
                std::cmp::Ordering::Less => Some(format!(
                    "{held}, whose record counts {acked} acknowledged acts"
                )),
                // A session that wrote no act of the pattern ran no fill and no stream.
                std::cmp::Ordering::Equal if acts == 0 && behind > 0 => Some(format!(
                    "{held}, one below its record's {acked} acknowledged acts, and that session wrote no \
                     act of the pattern, so each of its rows is a later command's"
                )),
                std::cmp::Ordering::Equal if behind > streamed => Some(format!(
                    "{held}, one below its record's {acked} acknowledged acts, and a later command's rows \
                     stand behind its fill's"
                )),
                _ => None,
            }
        })
    };
    let shared = || {
        let stopped = |ordinal: u64| {
            ordinal < latest.ordinal && interrupted.iter().all(|start| start.ordinal != ordinal)
        };
        opens.iter().find_map(|&(ordinal, session)| {
            let twin = |&&(other, held): &&(u64, u64)| other != ordinal && held == session;
            let &(twin, _) = opens.iter().find(twin).filter(|_| stopped(ordinal))?;
            let (first, second) = (twin.min(ordinal), twin.max(ordinal));
            Some(format!(
                "starts {first} and {second} opened under one session {session}, and start {ordinal} \
                 stopped clean ahead of the interruption of start {}, so each row of that session binds \
                 the recovery behind that interruption and the rows of the two starts cannot be told apart",
                latest.ordinal
            ))
        })
    };
    let on_pass = || {
        interrupted.iter().find_map(|interrupted| {
            let instant = interrupted.instant().filter(|instant| instant.pass().is_some())?;
            let (start, word) = (interrupted.ordinal, instant.word());
            Some(format!(
                "start {start} was armed with {word}, an instant of the capture pass, and no rule of this \
                 check judges a cycle behind one"
            ))
        })
    };
    doubled
        .or_else(|| unbound(ledger, opens))
        .or_else(on_pass)
        .or_else(between)
        .or_else(short)
        .or_else(shared)
}

/// `lowered` names the answer of an interrupted start that lowers no debt, where one stands: the start's fill
/// served no instant, so it ended by [`settled`], which returns only once the owner's record counts each act
/// that the fill sent as owed; the session of that start holds every act of the pattern, so the fill sent
/// each of them; the start's record is an answer to an ask; and it counts fewer owed acts than the pattern
/// has acts. Such an answer is none that
/// the fill ended on: a later answer of the tenure reported fewer owed acts than the fill had waited for, or
/// the fill was cut inside its wait. `check` sees no record of the fill's exit and cannot tell the two, and a
/// verdict is not to rest on the order in which the commands were meant to run, so it charges no miss by the
/// session's rows: the cycle is no result where no
/// miss fails under the record's own count, and a miss that fails under that lower count stands
/// (PROVEN-MISS). The words name the record's count, the session's rows of the pattern, and each filled key
/// among `missed` whose fill stands above the record's count, which the lower count would excuse. `missed`
/// holds the keys that any read of the judged tenure missed, the standing check's, the reuse record's and
/// those of the record of the start's checks, so a key that the `reuse` or an earlier check alone missed is
/// named as one that the standing check missed is.
///
/// A start that was armed with a held instant or with `streaming` is not read: its fill waits for no such
/// count, and its record is a hold's or the answer to the fill's one ask at its midpoint. A session that
/// holds a part of the pattern's acts is not read either: its fill was cut ahead of its wait, or it left the
/// pattern's end unsent.
fn lowered(
    interrupted: &[Interrupted],
    (ledger, stream): (&Ledger, Stream),
    missed: &BTreeSet<u64>,
) -> Option<String> {
    interrupted.iter().find_map(|start| {
        let settles = |instant: Instant| instant == Instant::Late || instant.pass().is_some();
        let waited = start.instant().is_none_or(settles);
        let answer = (start.record.as_ref()).filter(|record| waited && record.ask.is_some())?;
        let sent = |(at, line): &(u64, &Line)| {
            *at < stream.written && Some(line.session) == start.session
        };
        let acts: Vec<&Line> = ((0..).zip(&ledger.lines).filter(sent))
            .map(|(_, line)| line)
            .collect();
        let rows = acts.len() as u64;
        if rows != stream.acts || answer.owed >= rows {
            return None;
        }
        let owed = usize::try_from(answer.owed).unwrap_or(usize::MAX);
        let kept: BTreeSet<u64> = filled(ledger).into_iter().map(|(key, _)| key).collect();
        let above: BTreeSet<u64> = (acts.iter().skip(owed))
            .filter(|line| line.op == Op::Fill && kept.contains(&line.key))
            .filter(|line| missed.contains(&line.key))
            .map(|line| line.key)
            .collect();
        Some(format!(
            "the record of start {} is an answer that counts {} owed acts, and its session holds {rows} rows \
             of the pattern: the count is below those rows, and no record shows how that fill ended, so \
             the answer lowers no debt; of the keys that missed, \
             {above:?} were filled above the record's count",
            start.ordinal, answer.owed
        ))
    })
}

/// What a judgment that counted `failing` misses keeps of `refusal`, what else it could not read: first the
/// refusal that withholds its result, then the one that it names beside the failure. A miss that the rules
/// counted from records that read is taken away by no other record's fault, absence or disagreement, and
/// with no such miss the refusal stands as it reads. Each road that counts misses asks this one rule, with
/// the count that it has shown: [`ruled`], [`unserved`], [`changed`] and [`judged`] (PROVEN-MISS).
fn beside(failing: u64, refusal: Option<String>) -> (Option<String>, Option<String>) {
    match failing {
        0 => (refusal, None),
        _ => (None, refusal),
    }
}

/// `refused_too` states `why` in the report's member `refused`, behind what that member states already.
fn refused_too(report: &mut Value, why: &str) {
    let stated = report["refused"].as_str().map(str::to_owned);
    let joined = stated.map_or_else(|| why.to_owned(), |first| format!("{first}; {why}"));
    report["refused"] = joined.into();
}

/// The words of a cycle with no result whose rules attributed no miss: `why`, and behind it the count of
/// `keys`, the filled keys that missed at the standing check's first read. A rule that places the ledger's
/// rows named a fault, or the judgment was refused ahead of its rules on a miss, so neither a failure nor an
/// excuse of those misses was read, and the report lists the keys under `missed_unattributed`: a reader of
/// such a cycle sees that a loss is not excluded. With no such key the words are `why` alone.
fn unattributed(why: String, keys: &[u64]) -> String {
    match keys.len() {
        0 => why,
        count => format!(
            "{why}; {count} filled keys of the pattern missed at the check's first read, and no rule could \
             attribute them, so a loss is not excluded"
        ),
    }
}

/// `stood` names the standing failure that stands ahead of every rule and every refusal that withholds a
/// result: `check:1` or `check:2`, where `result` is a failure with that reason code. Rule 1 of the standing
/// check reads a hit's bytes against the versions the ledger and the pattern issue, and rule 2 reads a hit's
/// version against the ledger's last row of an invalidation of its key; an acknowledged invalidation binds a
/// recovery wherever its journal record lies. Neither read needs an owner's record or a reached instant. Every
/// other standing failure, `check:3` and those behind it, is none of the two. A `check:missed-fill` that
/// [`judged`] set for a carried miss is none of the two either: [`judged`] keeps it ahead of each refusal by
/// its own rule (PROVEN-MISS).
pub(super) fn stood(result: &Value) -> Option<&'static str> {
    let failed = result["ok"].as_bool() == Some(false);
    let rules = ["check:1", "check:2"];
    (rules.into_iter()).find(|rule| failed && result["reason_code"] == *rule)
}

/// `ruled` applies the crash's rules to the standing check's `result` and `report` and returns the report with
/// the crash's members beside the verdict: the `RESULT` object, or the reason the cycle is no result.
///
/// `interrupted` holds every interrupted start of the cycle, oldest first, and is not empty; its last start is
/// the one the judged start stands behind, whose instant and reuse [`unreached`] judges. `opens` names every
/// accepted open of the cycle with its session, as [`accepted_opens`] lists them: the interrupted starts', the
/// clean starts' and the judged start's. The cycle is no result
/// where [`admitted`] refuses the reuse record, which then counts for no rule: `ruled` holds the record to the
/// filled keys of the rows of `ledger` ahead of the record's first count, so a record that lists a key read
/// outside them, or a key twice, is refused as one
/// of another start or of counts that no `reuse` writes is; where an interrupted start
/// opened under the session of another interrupted start or of another start of `opens`, so that session's
/// rows and its debt cannot be told apart between them; where a ledger row stands under a session that no
/// start of `opens` names, as [`unbound`] reads the rows, so no rule places the row; where an interrupted start was
/// armed at an instant of the capture pass; where
/// `unreached` names a reason, a coverage that the ledger's fills do not back among them: the report's
/// `covered` is the admitted record's coverage as [`earned`] counts it; where an interrupted session holds
/// ledger rows and its owner left no record, so
/// what that session owes is unknown; where an interrupted session's rows cannot be placed against its record's
/// acknowledged acts; and where the count of filled keys among `missed` is another than the report's
/// `missed_fills`: the two are one count taken twice, so a difference is a fault of the harness's own account.
/// The result reads `check:1` where the reuse record names a hit with other bytes, whatever the standing
/// verdict reads; where the standing verdict holds and [`misses`] counts a miss that fails, it reads
/// `check:missed-fill`. `lacking` is what the first act of the pattern that the ledger lacks binds, as
/// [`Lacking`] names it: the invalidation in flight that [`misses`] takes, or the owed fill that [`owing`] reads.
/// A miss of that fill's key fails the cycle as a miss that [`misses`] counts as failing does, and the report
/// counts it in `missed_failing` and outside `missed_noted`, the count that is held to `missed_fills`: the key
/// is no filled key of the ledger, so the standing check counts no missed fill for it. A filled key that the
/// admitted reuse record names as missed is judged as a key whose first read by the standing check missed is,
/// also where that read found the key: `reuse` read the miss behind the same recovery, and a miss of an owed
/// fill fails the cycle at whichever of the two reads it was met. The report counts such a key in
/// `missed_failing` or `missed_passing` and outside `missed_noted`, which holds what the standing check's own
/// reads missed. A key of `earlier`, the keys that the record of the judged start's checks names ([`Missed`])
/// with the count of the ledger's rows at each key's latest miss,
/// is judged as a key whose first read by the standing check missed, by [`misses`], and is counted
/// like a key that the reuse record names as missed, outside `missed_noted`: a standing check of the start
/// read its miss and was about to refill it, so a later check of the start reads a hit of it, and the miss
/// of an owed
/// fill fails the cycle at every `check` of its start. Each of these misses is judged by the rows that its own
/// read could see: the standing check's by the whole ledger, the reuse record's by the rows ahead of that
/// record's first count, and one of `earlier` by the rows ahead of the count beside its key. A key that more
/// than one read missed fails where one of its misses fails, and it is counted once.
/// The rule on a credited key behind `late` takes such a
/// key only where its miss was read behind the pass, the count of rows at that miss at or past the pass's
/// last row: a miss that a check read ahead of the pass is the one that the pass refilled.
/// The owed fill that the ledger lacks is no filled key,
/// so no check refills it and no record names it. [`misses`] takes the rows
/// of each interrupted start's session inside its `owed`, and every row of the session of a clean start: a start
/// of `opens` below the latest interrupted one that is no interrupted start, whose tenure ended in a clean stop
/// that settled each act its owner acknowledged. A fill of a tenure that stopped clean so stays owed behind each
/// later interruption, unless a later row that binds invalidates its key.
/// The cycle yields no result when such a clean start shares its session with another start of `opens`: a
/// refill of that other start would bind as a fill of the clean start.
///
/// Two judgments stand ahead of every rule that withholds a result: a hit with other bytes, and a standing
/// failure of rule 2. Where the admitted reuse record names a hit with other bytes, or the standing verdict
/// reads `check:1`, the cycle fails with `check:1` whatever the interrupted start's record, the ledger's rows
/// against it and the two counts of missed fills read: the changed byte is read from the bytes and the ledger
/// and needs no owner's record. Where the standing verdict reads `check:2` and the reuse record names no such
/// hit, the cycle fails with `check:2` on the same ground, as [`stood`] states it; beside such a hit `check:1`
/// stands first. A reuse record that [`admitted`] refuses names no hit, so the refusal stands unless the
/// standing verdict itself reads `check:1` or `check:2`. Every other standing failure stays behind the rules
/// that withhold a result.
///
/// A third judgment stands ahead of each rule that withholds a result but those that place the rows it was
/// read from (PROVEN-MISS). Where [`misses`] counts a miss that fails, or the owed fill that the ledger lacks
/// missed, and [`misplaced`] names nothing and the two counts of missed fills agree, the result is no
/// longer withheld: it reads `check:missed-fill` where the standing verdict held and the standing failure
/// where it did not, `no_result` is null, and the report states the refusal that would have stood under
/// `refused`: a reuse record that [`admitted`] refuses, what [`unreached`] or [`unfilled`] names, an
/// interrupted session that left no record, an answer that counts fewer owed acts than its session's rows ([`lowered`]), and behind `late` what [`unrecorded`] names. Where
/// [`misplaced`] names a reason or the two counts differ, the count read rows that no rule attributes: the
/// cycle is no result, its words count the filled keys that missed at the standing check's first read, as
/// [`unattributed`] writes them, and the report lists those keys under `missed_unattributed`.
///
/// A session's rows are placed where they number its record's acknowledged acts, and where they number one
/// fewer and end inside its fill's rows: a kill can cost the ledger the row of the last acknowledgment and no
/// other. Rows above the acknowledged acts are placed behind an answer to an ask, whose owner served on and
/// acknowledged more, and are placed nowhere behind a hold's record: a parked owner acknowledges no further
/// act in its tenure, so a row above its count is no row of an act it acknowledged. The fill's rows of a
/// session are the pattern's acts that the ledger holds as its first rows and, behind a pattern that this
/// session wrote whole, at most the armed rounds of the fill's own stream: a pattern that the ledger holds
/// whole under two sessions gives neither of them the stream's rounds. A row of the session behind those is a
/// later command's, and the absent row then has no known place. The stream's rounds are allowed only to a session
/// that wrote an act of the pattern: a session that wrote no such act ran no fill, each of its rows is a later
/// command's, such as a refill of `reuse`, and where it holds a row and lacks one the absent row has no known
/// place either. A session with no row that lacks one lacks its one acknowledgment's, and rows two or more
/// below the acknowledged acts are placed nowhere.
///
/// **The late order.** Where the start that the judged start stands behind was armed with `late`, the rules
/// stand in one order, and for every other instant no line of the order above changes. First, as for every
/// cycle, a hit with other bytes and a standing failure of rule 2 fail the cycle whatever the records read.
/// Second, the rules on the records cut, and the cycle is no result: a reuse record that [`admitted`] refuses,
/// the rules on the records that [`withheld`] holds (sessions that cannot be told apart, a row that no rule
/// places, an interrupted session that holds rows and left no record or whose rows cannot be placed, a clean
/// start that shares its session), what [`unrecorded`] names of the owner's record and of the settle record,
/// and two counts of missed fills that differ. Third, a failing judgment that read a valid
/// record prints its failing `RESULT`: an owed fill that missed, as [`misses`] counts it over the ledger, the
/// sessions and the flight, a credited key that missed, and a standing verdict that fails another rule than
/// rule 1 or rule 2. A credited key that missed is a key that the admitted reuse record of the judged start
/// credits, as [`credited`] reads the record, whose refill's row the ledger holds, as [`backed`] reads it,
/// and that the standing check's first read missed: the owner
/// acknowledged the key's refill in the judged tenure, and the scan of that tenure did not find it. The
/// record's word alone charges no miss: a credited key with no such row charges nobody, and the rule on the
/// refill's rows then cuts the cycle where nothing else fails. Its miss
/// fails the cycle with `check:missed-fill`, as a missed fill that a recovery owes does, also where no row of
/// an interrupted session binds the key, and the report names the keys in a member `missed_refilled`, which
/// no other report states. Such a key counts once in `missed_failing` and none in `missed_passing`, and
/// `missed_noted` holds it as before. The rule rests on the tenure's size, as the rule on an owed fill does:
/// `start` with `late` sizes a tenure for the pattern and one round of `reuse`, so its owner evicts no key
/// for space. Fourth, the
/// rules of the event cut, and the cycle is no result: the precondition of the form, which [`unreached`] names
/// behind the record's rules, and [`unfilled`]: no `reuse` ran behind the judged start, its last `reuse`
/// had no refill acknowledged, or that `reuse` counts more refills acknowledged than the ledger holds fills,
/// under the judged start's session, of the keys that it credits. Any other cycle passes as the
/// standing verdict reads. So behind `late` a rule
/// of the event hides no failure that the cycle read behind a record that stands, and behind every instant
/// a miss that these rules counted stands as the third judgment above states it.
///
/// Behind `late`, where the owner's record holds its counts and is the one that the settle record names, the
/// report also
/// holds the members `settle` (the cycle's form), `timeout_us`, `late_writes`, `late_reads`, `late_others`,
/// `timeout_reports` and `window_closed`, the payload writes and the metadata commands the record names
/// outstanding, of which a metadata command may be a read (`held_payload_writes`, `held_metadata_commands`),
/// and of the cycle's last `reuse`, as [`admitted`] admits its record, three counts: the refills the owner
/// acknowledged (`reuse_refilled`) and the keys it left unanswered and unacknowledged (`reuse_unanswered`,
/// `reuse_unacked`). The reuse record names those keys. A count that no `reuse` took reads null: all three
/// where no `reuse` ran behind the last start, and the refills where that `reuse` counted none because its
/// start was not armed with `late`. A record that [`unrecorded`] refuses gives the report none of these
/// members, so no count of another ask stands beside the form that the settle record states.
pub(super) fn ruled(
    (interrupted, opens): (&[Interrupted], &[(u64, u64)]),
    reused: Option<&Reused>,
    (ledger, stream, lacking): (&Ledger, Stream, Option<Lacking>),
    (missed, earlier): (&BTreeSet<u64>, &BTreeMap<u64, u64>),
    (mut result, mut report): (Value, Value),
) -> (Value, Result<Value, String>) {
    let latest = interrupted.last().expect("an interrupted start");
    // The late order is a branch of the rules below, taken where the start that the judged start stands behind
    // was armed with `late`: `unsettled` is what the late rules name of its owner's record and settle record.
    let (late, unsettled) = (latest.instant() == Some(Instant::Late), unrecorded(latest));
    let stands = late && unsettled.is_none();
    let filled = domain_ahead(ledger, reused.map_or(0, |reused| reused.pass[0]));
    let (reused, foreign) = admitted(latest, reused, Some(&filled))
        .map_or_else(|why| (None, Some(why)), |reused| (reused, None));
    let sessions = binding(interrupted, opens);
    let (flight, lost) = match lacking {
        Some(Lacking::Flight(rows, key)) => (Some((rows, key)), None),
        Some(Lacking::Owed(key)) => (None, Some(key)),
        None => (None, None),
    };
    let (failing, passing) = misses(ledger, &sessions, missed, flight);
    let (noted, counted) = (failing + passing, report["missed_fills"].as_u64());
    // Three reads of the judged tenure can miss a key: the standing check's first read, the pass of `reuse`,
    // whose admitted record names its misses, and an earlier check of the start, whose record names the keys
    // that it was about to refill. Each miss is judged by the rows that its own read could see: the standing
    // check's by the whole of `ledger`, the reuse record's by the rows ahead of that record's first count, as
    // its keys are admitted by them, and a recorded one by the rows ahead of the count beside its key. So a row
    // behind a read excuses no miss of it, and a key that a later read found served is judged as well.
    // `fates` holds each key that one of these reads missed where its rows hold the key as filled, with whether
    // one of its misses fails: a key fails where one of them does, and it counts once. The count held to
    // `missed_fills` is `noted`, what the standing check's own reads missed.
    let one = |rows: &Ledger, key: u64| misses(rows, &sessions, &BTreeSet::from([key]), flight);
    let mut fates: BTreeMap<u64, bool> = BTreeMap::new();
    let mut judge = |rows: &Ledger, key: u64| {
        let (fails, passes) = one(rows, key);
        if fails + passes > 0 {
            *fates.entry(key).or_default() |= fails > 0;
        }
    };
    missed.iter().for_each(|&key| judge(ledger, key));
    if let Some(reused) = reused {
        let read = ahead(ledger, reused.pass[0]);
        reused.missed.iter().for_each(|&key| judge(&read, key));
    }
    for (&key, &rows) in earlier {
        judge(&ahead(ledger, rows), key);
    }
    // The keys that a read of the judged tenure missed: the words of an answer that lowers no debt name those of
    // them that were filled above the record's count.
    let any: BTreeSet<u64> = missed.iter().chain(fates.keys()).copied().collect();
    // Behind `late`, a key that the admitted reuse record credits and that the standing check's first read
    // missed: the owner acknowledged the key's refill in the judged tenure, and the scan of that tenure did
    // not find it. Its miss fails, also where no row of an interrupted session binds it. `fates` counts each
    // such key once, so one that an owed fill binds fails once, and the count held to `missed_fills` stays.
    // The record's word alone charges no miss: the key is charged only where the ledger holds the row of its
    // refill, as `backed` reads it. A credited key with no such row charges nobody, and `unfilled` then cuts
    // the cycle where nothing else fails. A key that the record of the start's checks names counts as one
    // that the standing check's first read missed only where that miss was read behind the pass: the count of
    // the ledger's rows at the key's latest miss is at or past the pass's last row. A miss that a check read
    // ahead of the pass is the one that the pass then refilled, and charges nobody.
    let gone: BTreeSet<u64> = match reused.filter(|_| late) {
        Some(reused) => {
            let refilled = backed(reused, &credited(reused), ledger, opens);
            let [_, ended] = reused.pass;
            let behind = |key: &&u64| earlier.get(key).is_some_and(|rows| ended <= *rows);
            let read = |key: &&u64| missed.contains(key) || behind(key);
            refilled.iter().filter(read).copied().collect()
        }
        None => BTreeSet::new(),
    };
    for key in &gone {
        if let Some(fails) = fates.get_mut(key) {
            *fails = true;
        }
    }
    let failing = fates.values().filter(|fails| **fails).count() as u64;
    let passing = fates.len() as u64 - failing;
    // The owed fill that the ledger lacks is no filled key of the ledger, so neither count of missed fills reads
    // its key: its miss fails beside the misses that `misses` counts, outside the count held to `missed_fills`.
    let failing = failing + u64::from(lost.is_some_and(|key| missed.contains(&key)));
    let differ = (counted != Some(noted)).then(|| {
        format!("the standing check counts {counted:?} missed fills and its reads show {noted}")
    });
    let other = reused.is_some_and(|reused| !reused.other.is_empty());
    // A hit with other bytes and a standing failure of rule 2 are read from the standing check's reads and the
    // ledger and need no owner's record: no rule that withholds a result stands ahead of either.
    let cut = match other || stood(&result).is_some() {
        true => None,
        // The late order: the rules on the records cut, as `withheld` holds them and with what the late rules
        // name of the owner's record and the settle record behind them; then a failing judgment that read a
        // valid record stands, uncut; then the rules of the event cut.
        false if late => foreign
            .or_else(|| withheld_by((interrupted, opens), (ledger, stream), |_| None))
            .or(unsettled)
            .or_else(|| lowered(interrupted, (ledger, stream), &any))
            .or(differ.clone())
            .or_else(|| {
                let fails = result["ok"].as_bool() != Some(true) || failing > 0;
                let event = || {
                    unreached(latest, reused, stream, ledger, opens)
                        .or_else(|| unfilled(reused, ledger, opens))
                };
                (!fails).then(event).flatten()
            }),
        false => foreign
            .or_else(|| withheld((interrupted, opens), reused, (ledger, stream)))
            .or_else(|| lowered(interrupted, (ledger, stream), &any))
            .or(differ.clone()),
    };
    // PROVEN-MISS: a miss that these rules counted stands ahead of each refusal but those of the rules that
    // place the rows it was counted from, and of the two counts that differ.
    let unplaced = misplaced((interrupted, opens), (ledger, stream), || None).or(differ);
    let shown = match &unplaced {
        Some(_) => 0,
        None => failing,
    };
    let (cut, named) = beside(shown, cut);
    // A cycle that one of those rules withholds is not silent about the filled keys that missed at the
    // standing check's first read: its words count them, and the report lists them.
    let adrift: Vec<u64> = match (&cut, &unplaced) {
        (Some(_), Some(_)) => {
            let filled = self::filled(ledger).into_iter().map(|(key, _)| key);
            let read = filled.chain(lost).filter(|key| missed.contains(key));
            read.collect()
        }
        _ => Vec::new(),
    };
    let cut = cut.map(|why| unattributed(why, &adrift));
    let holds = result["ok"].as_bool() == Some(true);
    let rule = match (other, holds && failing > 0) {
        (true, _) => Some("check:1"),
        (false, true) => Some("check:missed-fill"),
        (false, false) => None,
    };
    if let Some(rule) = rule {
        super::check::failed_as(&mut result, rule);
    }
    report["result"] = match &cut {
        None => result.clone(),
        Some(_) => Value::Null,
    };
    // The report states the coverage that the ledger's fills back, as `unreached` counts it.
    let backed = reused.map(|reused| Reused {
        covered: earned(reused, ledger, opens),
        ..reused.clone()
    });
    let reused = backed.as_ref();
    let members = json!({
        "interrupted": latest.ordinal,
        "interruptions": interrupted.len(),
        "instant": latest.instant().map(Instant::word),
        "owed": owed(latest),
        "missed_noted": noted,
        "missed_failing": failing,
        "missed_passing": passing,
        "ranges": latest.ranges(),
        "covered": reused.map_or(0, |reused| reused.covered),
        "no_result": &cut,
    });
    for (member, value) in members.as_object().into_iter().flatten() {
        report[member.as_str()] = value.clone();
    }
    if !gone.is_empty() {
        report["missed_refilled"] = json!(gone);
    }
    if let Some(named) = &named {
        refused_too(&mut report, named);
    }
    if !adrift.is_empty() {
        report["missed_unattributed"] = json!(adrift);
    }
    let record = latest.record.as_ref().filter(|_| stands);
    if let Some((record, kept)) = record.and_then(|record| Some((record, record.late?))) {
        let settle = latest.settled.as_ref().map(|settled| settled.settle);
        report["settle"] = json!(settle.map(late_completion::Form::word));
        report["timeout_us"] = kept.timeout_us.into();
        report["late_writes"] = kept.writes.into();
        report["late_reads"] = kept.reads.into();
        report["late_others"] = kept.others.into();
        report["timeout_reports"] = kept.reports.into();
        report["window_closed"] = kept.window_closed.into();
        report["held_payload_writes"] = record.outstanding.payload_writes.into();
        report["held_metadata_commands"] = record.outstanding.metadata_commands.into();
        report["reuse_refilled"] = json!(reused.and_then(|reused| reused.acked));
        report["reuse_unanswered"] = json!(reused.map(|reused| reused.unanswered.len()));
        report["reuse_unacked"] = json!(reused.map(|reused| reused.unacked.len()));
    }
    (report, cut.map_or(Ok(result), Err))
}

/// `reported` returns the standing report of start `ordinal` as the standing check `handed` it,
/// when the report is a JSON object whose `form`, `run`, `cycle`,
/// `ordinal`, `arm` and `replacement` match the values [`commands::check_report`] produces for `exercise` and
/// `ordinal`: every member that the standing check's writer fixes for the exercise and the start, so a report
/// of the other arm, or of another event's replacement member, is no report of this check. It leaves `result`
/// and `missed_fills` unread, which the check's own judgment gives, and drops a member `missed_carried` that
/// the handed report holds: the report that [`checking`] publishes states that count for its own verdict alone.
///
/// # Errors
///
/// `reported` names the report in errors for invalid JSON, non-object JSON values, and a report of another
/// form, run, cycle, ordinal, arm or replacement member.
pub(super) fn reported(
    exercise: &Exercise,
    ordinal: u64,
    handed: &Handed,
) -> Result<Value, String> {
    let name = &handed.name;
    let parsed = |text: &str| {
        serde_json::from_str::<Value>(text.trim_end()).map_err(|error| format!("{name}: {error}"))
    };
    let mut report = parsed(&handed.text)?;
    if !report.is_object() {
        return Err(format!("{name} is no object"));
    }
    let own = parsed(&commands::check_report(exercise, ordinal, &Value::Null, 0))?;
    let fixed = ["form", "run", "cycle", "ordinal", "arm", "replacement"];
    let held = (fixed.iter()).all(|member| report.get(*member) == own.get(*member));
    if let Some(members) = report.as_object_mut() {
        members.remove("missed_carried");
    }
    match held {
        true => Ok(report),
        false => Err(format!(
            "{name} is of another form, run, cycle, ordinal, arm or replacement"
        )),
    }
}

fn line_of(printed: &str, tag: &str) -> Option<String> {
    lines_of(printed, tag).next().map(str::to_owned)
}

/// `lines_of` is what stands behind `tag` in each line of `printed` that it opens, in their order.
fn lines_of<'p>(printed: &'p str, tag: &'p str) -> impl Iterator<Item = &'p str> {
    let line = move |line: &'p str| line.strip_prefix(tag)?.strip_prefix(' ');
    printed.lines().filter_map(line)
}

/// `left` is what the standing check of start `start` left: the `RESULT` and the `CLOCK` that it printed, and its
/// report as [`reported`] reads it.
///
/// # Errors
///
/// A line that was not printed or does not parse, and the refusal of [`reported`].
fn left(
    exercise: &Exercise,
    start: u64,
    (handed, printed): (&Handed, &str),
) -> Result<(Value, String, Value), String> {
    let lines = line_of(printed, "RESULT").zip(line_of(printed, "CLOCK"));
    let (result, clock) = lines.ok_or("the standing check printed no RESULT and CLOCK")?;
    let result = serde_json::from_str::<Value>(result.trim_end())
        .map_err(|error| format!("{}: {error}", record_name("check", start)))?;
    Ok((result, clock, reported(exercise, start, handed)?))
}

/// `voided` is the report of start `start` for a cycle that [`judged`] refused with an outer error: the standing
/// report of that start, as [`reported`] reads `handed`, with a null `result` and `why` under
/// `no_result`.
///
/// # Errors
///
/// The refusal of [`reported`], behind which [`checking`] publishes no report.
pub(super) fn voided(
    exercise: &Exercise,
    start: u64,
    handed: &Handed,
    why: &str,
) -> Result<Value, String> {
    let mut report = reported(exercise, start, handed)?;
    (report["result"], report["no_result"]) = (Value::Null, why.into());
    Ok(report)
}

pub(crate) fn check_command(var: Var<'_>) -> i32 {
    let taking = match Form::read(var) {
        Ok(taking) => taking,
        Err(why) => return usage(&why),
    };
    match stated_as(var, (0, (own_euid(), &Host::system()))) {
        Ok(exercise) => {
            let taking = taking.map(|form| Taking {
                form,
                bound: exercise.base.bytes,
                own: demanded(),
            });
            check_under(exercise, StateDir::Of(0), taking)
        }
        Err(why) => usage(&why),
    }
}

/// `check_in` is the check of a caller that reads no takeover's word, as the check of a kind that one host alone
/// reaches does: it judges with no form.
pub(crate) fn check_in(exercise: Exercise, state: StateDir) -> i32 {
    check_under(exercise, state, None)
}

/// `check_under` runs the check in `state` with what the form of the word takes, or with none.
fn check_under(exercise: Exercise, state: StateDir, taking: Option<Taking>) -> i32 {
    let seen = Seen {
        boot: Host::system().instance_and_boot().map(|(_, boot)| boot),
        host_time: in_host_time(Path::new("/proc")).unwrap_or(false),
    };
    let seams = (commands::answering, commands::remote);
    let given = (state, taking);
    checking(exercise, given, &seen, seams, &mut clock_us, &mut Printed)
}

/// What a case hands [`JUDGED`]: a reader of the ledger that the crash's rules judge.
#[cfg(test)]
type Judging = Box<dyn FnOnce(&Ledger)>;

#[cfg(test)]
thread_local! {
    /// `AHEAD` runs once in [`checking`], behind that command's own looks at the state directory and just ahead
    /// of the standing check.
    pub(super) static AHEAD: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    /// `STOOD` runs once in [`checking`], between the standing check's return and the first read of the
    /// judgment.
    pub(super) static STOOD: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    /// `JUDGED` runs once in [`checking`] with the ledger that the crash's rules judge, ahead of their first
    /// read and under the ledger's lock.
    pub(super) static JUDGED: RefCell<Option<Judging>> = const { RefCell::new(None) };
    /// `ATTRIBUTED` runs once in [`concluded`], behind the answer of [`read_start`] and ahead of the
    /// judgment's own selection of the start.
    pub(super) static ATTRIBUTED: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// `checking` runs the standing check under its own hold of the state directory, with its connection inside a
/// [`Tap`], its lines held back and its report handed to a publisher that keeps the record's name and the
/// report's text in memory and writes no entry. It then judges the cycle as [`judged`] does, in the directory
/// that hold pins and for the start that [`read_start`] names: the one the standing check judged. The
/// standing check leaves the start it selected with the digest of that start's record, taken from the one
/// read that selected the start and gave the check its clock ([`commands::Kept`]), and [`read_start`] holds
/// the start it names to
/// both, behind no later start and behind one: the command publishes a report, and prints the standing
/// check's clock, only under the start whose record's bytes gave that clock. Ahead of the standing check it
/// reads the last start of that directory, by [`super::check::sampled`], which takes the hold and the sample
/// of the reading exercise's check as well: it reads that start for its look at a takeover's form and for
/// the judgment behind a standing exit of 1, and holds no judged start to it. `sampled` hashes that start's
/// record for both checks, and this one drops the digest.
///
/// Where the standing check exits 0 it takes the ledger's lock over from that check, through
/// [`commands::Seam::keeping`], with the ledger that check judged, and holds the lock with no release from
/// that check's read of the ledger to the command's one publication. The ledger that the crash's rules judge
/// is the one that the standing check hands: the rows it read under the lock and, behind them, the row that
/// it appended for each refill that its owner acknowledged, in the book's order. The standing check appends
/// such a row behind each of those refills or exits above 0, and hands the count of the rows it read, so the
/// rules tell the two apart. The rules open the
/// ledger no second time, so no row of another command stands between the two judgments. The publication runs
/// under the lock on every way out that publishes, and [`concluded`] lets the lock go behind it, ahead of the
/// lines; on a way out that publishes nothing the lock is let go as the judgment ends. The ledger's lock is
/// taken without waiting, so a second `check` of the state directory that starts while this one holds it is
/// refused by its standing check with exit 2 and the ledger's words, and has handed no report and begun no
/// publication: two `check` commands of a state directory never publish at one time, and the report's staging
/// name is one writer's from its check of the staging file to its rename.
///
/// The standing check repairs what it judges: behind an admitted cold open it refills each first miss of a
/// filled key, and a later `check` of the start then reads a hit. So `checking` has it record those misses,
/// through [`commands::Seam::noting`]: under the ledger's lock and ahead of its first refill's send the
/// standing check writes `cell-missed.<ordinal>` for the start it judges ([`Missed`]), with the digest of
/// that start's record as its selection read it. The record states what a check missed and was about to
/// refill, whether or not the refill was sent. It stays behind the command's publication, and each `check`
/// of the start judges its keys beside the check's own reads, the one that wrote it among them: behind an
/// interrupted start by the rules of [`ruled`], and behind none by the rule on a tenure that owes its own
/// fills ([`recorded_alone`]). So a miss of an owed fill fails the cycle at every `check` of its start.
/// Behind `late`, a recorded miss that a check read ahead of the start's `reuse` is not held against the
/// refill that the pass then had acknowledged ([`ruled`]). A `check` that comes to the ledger's lock behind
/// this one's release runs as it would alone, with that record standing.
///
/// A record that cannot be read or written, a record of another launch among them, has no refill sent.
/// Where the standing check meets it at its note, that check exits 1 and hands no report, so this command
/// publishes nothing and writes no void. One exception: where that check's scan had read a hit that fails
/// rule 1 or rule 2, it exits 0 with that failure, and the report names the refusal under `refused`. Behind
/// `late` that exit of 1 is judged as the one of a scan that did not finish ([`unfinished`]), and a hit with
/// other bytes or a failing miss that a reuse record of the cycle carries then fails the cycle. Where
/// the judgment meets the record, at a check that had nothing to refill, [`judged`] refuses the cycle with
/// an outer error and the command publishes the start's report with a null `result`. The other exception:
/// a failure that stands ahead of a refusal there, a standing failure of rule 1 or of rule 2 or a proven
/// miss, is published with the refusal under `refused`.
///
/// Behind the standing check's return it publishes at most one report under the final name
/// `cell-check.<ordinal>`, so no entry of this command stands there while its judgment runs:
///
/// - none, where the standing check exits above 0, which hands no report;
/// - none, where the start that the standing check judged is unknown: a report names the start it judges. The
///   start is unknown too where the record under the selected start's name is another one at the judgment
///   than the one that gave the standing check its clock, or does not read there, behind no later start and
///   behind one;
/// - the standing report as that check handed it, ahead of the lines it passes through, where [`judged`]
///   returns `None`;
/// - the report as [`judged`] returns it, where the crash's rules judged the cycle or a standing failure was
///   kept ahead of a refusal;
/// - the standing report of the judged start with a null `result` and the reason under `no_result`, as
///   [`voided`] builds it, where [`judged`] refuses the cycle with an outer error; a report that [`reported`]
///   refuses is told and none is published.
///
/// A cycle that `taking` arms has the takeover's records in that one report and its rules behind the crash's, as
/// [`Taken::ruled`] states them, also where [`judged`] returns `None`. `taking` is the form with the byte bound below
/// which the named extents of the cycle's starts lie, the owner's.
///
/// A publication replaces a regular file that stands at the name, and fails on an entry of another kind that
/// its lookup ahead of the write finds there. An entry of another kind that takes the name behind that lookup
/// is not refused by it: the rename replaces it where a regular file can replace it, a FIFO or a link among
/// them, and fails on a directory.
/// One that fails is told, exits 1 with no `RESULT`,
/// and is followed by no second publication under that name, which would meet the entry at the
/// staging name, which can be another writer's; the report's bytes can stand at the name then, since
/// [`state::publish`] can fail behind its rename.
///
/// It exits 2 for a state directory it cannot hold, for an
/// input that lies inside it and for a start history it cannot read ahead of the standing check. It exits 2 as well
/// for a word that the cycle does not take ([`takeover::judges`]), both ahead of the standing check and for the
/// start that the check turns out to judge, whose owner can state its form behind the first look. None of these
/// publishes a report or prints a line. The standing
/// check requests its connection while its [`Book`] holds the ledger's lock. For a warm or cold open,
/// `checking` reads the ledger with [`scanned`]. When [`unended`] returns a refusal reason, the standing check
/// reports the reason and the usage text, and `checking` exits 2. The standing check sends a refill before
/// appending its row. If the standing check refuses before requesting a connection, `checking` returns the
/// standing check's exit code, and `checking` exits 1 before connecting if [`scanned`] fails. `checking` exits
/// as the standing check where that exits above 0 and its lines are written, and passes those lines through. It
/// exits 1 and prints no `RESULT` for a cycle that is no result. It exits 1 too where a line cannot be written,
/// behind the publication of the report where it publishes one, and lines written ahead of that failure,
/// `RESULT` among them, can stand on the output. Else it exits 0
/// behind `RESULT` and `CLOCK`, also behind a standing failure of rule 1 or of rule 2, a hit with other bytes
/// in a reuse record of the cycle, or a hit that the tap kept behind a refused open and that fails one of the
/// two rules, that [`judged`] kept ahead of a refusal, and behind a miss that the rules counted and that
/// [`judged`] or [`ruled`] kept beside a refusal (PROVEN-MISS). The `Err` of [`judged`]'s
/// [`Verdict`] carries [`ruled`]'s reason, which the published report holds, and `checking` returns
/// `failed(&why)` for it.
/// Behind a standing exit of 1 that came ahead of that check's report, whatever end the check took, a read
/// with no answer, a refill of its own that ended with an error or with no acknowledgment and a connection
/// that failed among them, the standing check
/// printed no `RESULT` and handed no report, and [`unfinished`] judges a cycle behind `late` in the same pinned
/// directory, for the last start that `checking` read ahead of the standing check and for no other: where a
/// hit with other bytes was read ahead of that end, or a reuse record of the cycle names one or carries a
/// miss that fails, `checking`
/// prints that `RESULT` and
/// `CLOCK` and exits 0, as a check does behind a rule that fails. One standing exit of 1 stays that
/// exit with its lines and no further write: the one behind a scan that finished ([`unpublished`]), and no
/// report is published behind that.
/// Behind a standing exit of 2 it reads no record
/// and writes no report.
pub(crate) fn checking<C: Call>(
    mut exercise: Exercise,
    (state, taking): (impl Into<StateDir>, Option<Taking>),
    seen: &Seen,
    (listening, connect): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    let _said = super::super::cell::said::Deferred::begin();
    let form = taking.map(|taking| taking.form);
    let held = {
        let mut inputs = vec![("WORKLOAD", exercise.workload.as_path())];
        if let Some((open, ledger)) = &exercise.peer {
            inputs.push(("PEER_OPEN", open.as_path()));
            inputs.push(("PEER_LEDGER", ledger.as_path()));
        }
        state.into().held(&exercise.base.state, &inputs)
    };
    let held = match held {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let sampled = match super::check::sampled(held) {
        Ok(sampled) => sampled,
        Err(error) => return usage(&format!("the state directory: {:?}", error.kind())),
    };
    let (held, start) = (sampled.dir, sampled.start);
    exercise.base.state = commands::pinned(&held);
    if let Err(why) = takeover::judges(&exercise.base, start, form) {
        return usage(&why);
    }
    let reads = RefCell::new(Reads::default());
    // Behind a refused open that no owner listens behind, the standing check makes no request.
    let heard = |dir: &Path| {
        let listens = listening(dir);
        reads.borrow_mut().silent = listens == Ok(false);
        listens
    };
    let unended_fill = Cell::new(false);
    let tapped = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        reads.borrow_mut().adopted = opening.open == Opened::Refused;
        if let (Opened::Warm | Opened::Cold, Some(session)) = (opening.open, opening.session)
            && let Some(why) = unended(pattern, &scanned(exercise)?, session)
        {
            unended_fill.set(true);
            return Err(format!("{why}\n{USAGE}"));
        }
        connect(exercise, pattern, opening).map(|call| Tap::over(call, &reads, (pattern, opening)))
    };
    let mut handed = None;
    let mut hold = |_: &Path, name: &str, report: &[u8], _: commands::Put| {
        let text = String::from_utf8(report.to_vec())
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let name = name.to_owned();
        handed = Some(Handed { name, text });
        Ok(())
    };
    let mut printed = Vec::new();
    let seams = (heard, tapped);
    let publisher: commands::Publish<'_> = &mut hold;
    let mut kept = None;
    // The standing check records the misses that it is about to refill, under the ledger's lock and ahead of
    // its first refill's send. What refused a note is kept for the report of a failure that stands beside it.
    let unnoted = RefCell::new(None::<String>);
    let mut note = |(start, read): (u64, &Started), held: (u64, &Ledger), keys: &[u64]| {
        let noted = Missed::noted(&exercise, (start, &read.launch), held, keys);
        if let Err(why) = &noted {
            *unnoted.borrow_mut() = Some(why.clone());
        }
        noted
    };
    let mut marked = None;
    let seam = commands::Seam::keeping(publisher, &mut kept)
        .noting(&mut note)
        .stating(&mut marked);
    #[cfg(test)]
    if let Some(ahead) = AHEAD.take() {
        ahead();
    }
    let standing = commands::checked(&exercise, seen, seams, clock, &mut printed, seam);
    if unended_fill.get() {
        return 2;
    }
    #[cfg(test)]
    if let Some(between) = STOOD.take() {
        between();
    }
    let printed = String::from_utf8_lossy(&printed);
    let exit = match (standing, handed, kept) {
        (0, Some(handed), Some(kept)) => {
            let reads = reads.into_inner();
            #[cfg(test)]
            if let Some(judged) = JUDGED.take() {
                judged(&kept.ledger);
            }
            let stood = (&handed, &*printed);
            let unnoted = unnoted.into_inner();
            concluded(
                (&exercise, taking, marked),
                &reads,
                stood,
                (kept, unnoted),
                out,
            )
        }
        // The standing check exits 0 only behind its publisher's answer and with the ledger's hold left to its
        // caller, so this arm judges no cycle.
        (0, ..) => failed("the standing check exited 0 and handed no report or no ledger"),
        _ => {
            // A standing exit of 1 judges nothing. Ahead of its report that check stopped at some end,
            // whichever: behind `late`, a hit with other bytes that was read ahead of that end fails the cycle.
            // The one exit of 1 that stays as it is follows a scan that finished, and nothing is published
            // behind it.
            let own = match standing {
                1 if !unpublished(&exercise, start, &reads.borrow()) => {
                    match unfinished(&exercise, start, &reads.borrow(), seen) {
                        Ok(own) => own,
                        Err(why) => {
                            told(format_args!("{why}"));
                            // No report follows this refusal, so its words are the one place that names
                            // the keys that the scan read with other bytes.
                            let other = &reads.borrow().other;
                            if !other.is_empty() {
                                told(format_args!(
                                    "the scan read keys {other:?} with other bytes"
                                ));
                            }
                            None
                        }
                    }
                }
                _ => None,
            };
            match own {
                // A verdict behind a standing exit of 1 is `unfinished`'s own, and the check exits 0 behind
                // its lines.
                Some((result, clock)) => {
                    let lines = tagged(out, "RESULT", &result.to_string())
                        .and_then(|()| tagged(out, "CLOCK", &clock));
                    exited(lines, 0)
                }
                None => {
                    let lines = out.write_all(printed.as_bytes()).and_then(|()| out.flush());
                    exited(lines, standing)
                }
            }
        }
    };
    drop(held);
    exit
}

/// `exited` returns `exit` behind lines that were written, or tells the failure of their write and returns 1.
fn exited(lines: std::io::Result<()>, exit: i32) -> i32 {
    match lines {
        Ok(()) => exit,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}

/// `concluded` ends a `check` whose standing check exited 0: it judges the cycle from what that check left,
/// `reads`, the report it `handed`, the lines it `printed` and what it `kept`, the ledger it judged with the
/// count of the rows it read ahead of its refills, publishes the one report
/// of the command as [`checking`] states it, prints the lines and returns the exit status. What that check
/// kept also names the start it selected with the digest of the record that gave it its clock, and
/// [`read_start`] holds the judged start to both. `marked` is the boundary
/// record that the standing check judged by: the rules of a takeover and the report take that reading of it and no
/// other. The standing check's lines `INVALIDATED` follow the verdict's. Every publication
/// goes under the name the report was handed under, which
/// [`read_start`] holds to the judged start. The judgment's own selection reads the start's record once
/// more: where it reads another than the handed one, `concluded` publishes nothing, as for a start that
/// [`read_start`] does not name.
///
/// The `Book` of `kept` holds the ledger's lock, which the standing check took for its read of the ledger and never let go.
/// The judgment and the one publication run under it, and `concluded` drops it behind that publication's
/// answer, ahead of the lines; on a way out that publishes nothing it drops it as it returns. A start that the check
/// judged under another form than `taking` ends it with 2 on such a way out.
fn concluded(
    (exercise, taking, marked): (&Exercise, Option<Taking>, Option<Marked>),
    reads: &Reads,
    (handed, printed): (&Handed, &str),
    (kept, unnoted): (commands::Kept, Option<String>),
    out: &mut impl Write,
) -> i32 {
    let commands::Kept {
        ledger,
        rows,
        book,
        start,
        launch,
    } = kept;
    let witnesses = (reads.session, reads.adopted);
    let read = read_start(exercise, (start, &launch), witnesses, handed);
    #[cfg(test)]
    if let Some(between) = ATTRIBUTED.take() {
        between();
    }
    if let Ok(read) = &read
        && let Err(why) = takeover::judges(&exercise.base, *read, taking.map(|taking| taking.form))
    {
        return usage(&why);
    }
    let judgment = read.map_err(|why| (None, why)).and_then(|read| {
        let stood = (handed, printed);
        let judged = judged(exercise, (read, &launch), reads, stood, (&ledger, rows));
        let judged = judged.and_then(|judged| {
            if taking.is_none() && unnoted.is_none() {
                return Ok(judged);
            }
            let (mut report, verdict) = match judged {
                Some(judged) => judged,
                None => {
                    let (result, clock, report) = left(exercise, read, stood)?;
                    (report, Ok((result, clock)))
                }
            };
            // The standing check exits 0 behind a note that failed only with a failure that its scan had
            // proven, a hit with other bytes: the report names what refused the note beside that failure.
            let named = |report: &Value| report["refused"].as_str().map(str::to_owned);
            if let Some(why) = &unnoted
                && !named(&report).is_some_and(|stated| stated.contains(why.as_str()))
            {
                refused_too(&mut report, why);
            }
            Ok(Some(match taking {
                Some(taking) => {
                    Taken::of(exercise, read, taking, marked.clone()).ruled(report, verdict)
                }
                None => (report, verdict),
            }))
        });
        // A judgment that selected another start record than the handed one knows no judged start, so nothing
        // is published for it: no verdict and no void.
        judged.map_err(|unjudged| match unjudged.relaunched {
            true => (None, unjudged.why),
            false => (Some(read), unjudged.why),
        })
    });
    let name = &handed.name;
    let mut book = Some(book);
    let mut publish = |report: &str| {
        let published = state::publish(&exercise.base.state, name, report.as_bytes());
        drop(book.take());
        published
    };
    let lines = match judgment {
        Ok(None) => {
            if let Err(error) = publish(&handed.text) {
                return failed(&format!("the check report: {:?}", error.kind()));
            }
            out.write_all(printed.as_bytes()).and_then(|()| out.flush())
        }
        Ok(Some((report, verdict))) => {
            if let Err(error) = publish(&format!("{report}\n")) {
                return failed(&format!("{name}: {:?}", error.kind()));
            }
            match verdict {
                Ok((result, clock)) => tagged(out, "RESULT", &result.to_string())
                    .and_then(|()| tagged(out, "CLOCK", &clock))
                    .and_then(|()| {
                        let mut stood = lines_of(printed, INVALIDATED);
                        stood.try_for_each(|line| tagged(out, INVALIDATED, line))
                    }),
                Err(why) => return failed(&why),
            }
        }
        Err((read, why)) => {
            // A report names the start it judges, so a cycle whose judged start is unknown gets none.
            if let Some(read) = read {
                let voided = voided(exercise, read, handed, &why).and_then(|mut report| {
                    if let Some(taking) = taking {
                        Taken::of(exercise, read, taking, marked.clone()).stated(&mut report);
                    }
                    publish(&format!("{report}\n"))
                        .map_err(|error| format!("{name}: {:?}", error.kind()))
                });
                if let Err(unwritten) = voided {
                    told(format_args!("the check report: {unwritten}"));
                }
            }
            return failed(&why);
        }
    };
    exited(lines, 0)
}

/// `Signals` are the cycle's units with the act of `kill`: SIGKILL to every process of a unit.
pub(crate) trait Signals: Units {
    fn kill(&mut self, unit: &str, limit_us: u64) -> Result<(), String>;
}

/// The words of `systemctl` that send SIGKILL to every process of `unit`.
pub(super) fn kill_words(unit: &str) -> Vec<String> {
    let words = ["kill", "--signal=SIGKILL", "--"].map(str::to_owned);
    (words.into_iter())
        .chain([format!("{unit}.service")])
        .collect()
}

impl Signals for Systemd {
    fn kill(&mut self, unit: &str, limit_us: u64) -> Result<(), String> {
        let ran = self.ran("systemctl", &kill_words(unit), (false, limit_us));
        match ran.map_err(|error| format!("systemctl kill {unit}: {error}"))? {
            (status, _) if status.success() => Ok(()),
            (status, _) => Err(format!("systemctl kill {unit}: {status}")),
        }
    }
}

/// What the units of a `kill` noted: the units that took the signal, and the count of live units in the last
/// listing.
#[derive(Default)]
struct Killed {
    units: Vec<String>,
    live: Option<usize>,
}

/// `Killing` stands for the cycle's units inside the standing stop. Where the stop ends a unit, `Killing` kills
/// it and records its name. The standing stop waits for the unit to end after `Killing::stop` returns
/// `Stopped::Ended`. The stop asks `Killing` whether a unit was launched over the state directory it holds, and
/// `Killing` answers with the read of the units it wraps, so a unit that this read refuses takes no signal.
struct Killing<'k, S> {
    units: S,
    killed: &'k RefCell<Killed>,
}

impl<S: Signals> Units for Killing<'_, S> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        let live = self.units.active(prefix, limit_us);
        self.killed.borrow_mut().live = live.as_ref().ok().map(Vec::len);
        live
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.units.kill(unit, limit_us)?;
        self.killed.borrow_mut().units.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.units.launched_over(unit, state, limit_us)
    }
}

/// `kill_command` runs `kill` behind the guard of the exercise's other commands, which admits fewer spellings of
/// the state path than the standing stop's guard of a recovery. As the standing stop does, it opens the state
/// directory once and reads each record through that handle. It runs the standing stop of its kind ahead of the
/// lifecycle lock, where a refusal is a usage error. Under that lock `kill_run` reads the identity record once
/// and makes that stop's comparison on that read, through [`identified`] and [`compared`], so this command
/// hands it the kind's release and no second read of the identity. It reads its base once, at its start, and
/// uses that base throughout: the stop of its kind takes it, and its `own` resolves no path and reads no
/// identity, so a state path that another entry takes behind the hold ends no kill ahead of its signal. Its
/// release is the standing release's two parts, the settlement and the `RELEASE` line, with the line written
/// into the buffer that `kill_run` prints behind its `KILL` lines, and it answers with the settlement's refusal
/// where the device was not released, beside the directory that the settlement's step admitted under the owner
/// lock, as [`commands::released_by`] returns it.
pub(crate) fn kill_command(var: Var<'_>) -> i32 {
    if let Err(why) = Form::read(var) {
        return usage(&why);
    }
    let host = Host::system();
    let caller = (own_euid(), &host);
    let stop =
        |base: &Base| commands::ebs_stop(base, Binder::new(Host::system(), base.state.clone()));
    let read = Reader(var).stop_base().and_then(|base| {
        commands::ruled(&base, 0, caller)?;
        let held = commands::state_opened(&base.state, 0)?;
        let state = commands::pinned(&held);
        let base = Base { state, ..base };
        stop(&base)?;
        Ok((base, held))
    });
    let (base, held) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let boot = host.instance_and_boot().map(|(_, boot)| boot);
    let custody = (boot.as_deref(), no_iommu_allowed());
    let own = || {
        let binder = Binder::new(Host::system(), base.state.clone());
        Ok(move |serial: &str, limit: u64, line: &mut Vec<u8>| {
            released_into(&binder, serial, limit, line)
        })
    };
    let units = Systemd::new(base.limit_s);
    kill_run(
        &base,
        &held,
        units,
        &mut clock_us,
        own,
        custody,
        &mut Printed,
    )
}

pub(crate) fn released_into(
    binder: &dyn commands::Owner,
    serial: &str,
    limit: u64,
    line: &mut Vec<u8>,
) -> (Result<(), String>, Option<(u64, u64)>) {
    let reads = (
        super::super::cell::measure::kernel_read,
        super::super::cell::measure::unrecorded_read,
    );
    let timed: Clock<'_> = (&mut clock_us, limit);
    let settled = commands::settled_on(binder, serial, None, timed, reads);
    let refused = settled.0.1.as_ref().err().cloned();
    let (freed, held) = commands::released_by(settled, line);
    let answer = match freed {
        true => Ok(()),
        false => Err(refused.unwrap_or_else(|| "the RELEASE line".to_owned())),
    };
    (answer, held)
}

/// `identified` makes the one read of the identity record that `kill_run` makes under the lifecycle lock: the
/// record's serial, or `None` where the state directory holds no identity record, which the cell's reader
/// answers with [`NO_IDENTITY`].
///
/// # Errors
///
/// `identified` returns the read's error for an identity record that stands and does not read as the cycle's:
/// one that cannot be read, is malformed or is of another run, cycle or size.
fn identified(state: &Path, base: &Base) -> Result<Option<String>, String> {
    match super::super::cell::exercise::identity_serial(state, base) {
        Ok(serial) => Ok(Some(serial)),
        Err(why) if why == NO_IDENTITY => Ok(None),
        Err(why) => Err(why),
    }
}

/// `compared` holds `held`, the serial of the one read that `kill_run` makes of the identity record under the
/// lifecycle lock, to the mappings file of `state`: the comparison of the standing stop of the EBS kind, made
/// on the read that `kill_run` chooses its path by. The standing stop's own function reads the identity record
/// itself and passes where that read fails, so a `kill` that ran it under the lock would compare one read and
/// act on another.
///
/// # Errors
///
/// `compared` returns the refusal of the mappings file, and an error where a mappings file that reads records
/// another serial than `held`. With no mappings file, and with no identity record, it compares nothing.
fn compared(state: &Path, held: Option<&str>) -> Result<(), String> {
    match (super::super::cell::binding::stop_serial(state)?, held) {
        (Some(recorded), Some(held)) if recorded != held => {
            Err("the mappings file records another device than the state directory's".to_owned())
        }
        _ => Ok(()),
    }
}

/// `kill_run` runs the standing stop's parts over units that kill, in the stop's order. It reads the state
/// directory and takes its lock through `held`, and hands that directory's device and inode to each wait, which
/// signals a listed unit only where [`Units::launched_over`] accepts it for that pair. It takes the stop's
/// lifecycle lock ([`commands::alone`]), which waits while another command holds the lock and signals no unit
/// meanwhile. Under that lock, ahead of its first listing of the units, it reads the identity record once
/// ([`identified`]), holds that read to the mappings file through [`compared`] and then calls `own`, which
/// returns the release of the command's kind; where one of the three returns `Err`, `kill_run` exits 2 there,
/// ahead of any signal, as the standing stop does behind its own comparison. So it exits 2 for an identity
/// record that stands and does not read as the cycle's, and for one of another serial than a mappings file
/// that reads records. Behind
/// `own` come the stop's wait for each unit's end, its release and its
/// final scan of the start history ([`commands::stopped`]). `kill_run` selects its path by that one read, and
/// the release runs on the identified path alone. Where no identity record stands,
/// `kill_run` holds the lock while waiting for each unit's end ([`ended`]). Like the
/// standing stop, `kill_run` exits 2 on this path when no unit took the signal, the wait passed and the standing
/// custody rule ([`commands::custody_exit`]) keeps 2; every other outcome of this path is a cut.
/// On the identified path the release answers with its result beside the device and inode of the directory that
/// its settle step admitted under the owner lock, `None` where the step admitted none, and `kill_run` hands that
/// pair to [`commands::stopped`], which returns an error where it is another than `held`'s: the kill is a cut
/// then, behind a release that ran.
///
/// The standing stop exits 1 behind a start that left no clean end record, as every killed start does, so
/// `kill_run` reads its own exit: 0 where a unit took the signal, the last listing shows no live unit, the
/// lock, the wait and the final scan each passed, the release ran and answered that the device is released, its
/// settle step admitted no other directory than `held`'s, no custody mark stands and every line was written;
/// and 1 otherwise, with each reason told.
///
/// It writes nothing while the stop works. Behind the release it writes one `KILL` line for each unit that took
/// the signal; then, where the release ran, the `RELEASE` line that the release left in its buffer; then, only
/// where no IOMMU is allowed and the stop mark holds this boot's id, `CUSTODY`. A line that cannot be written
/// is a cut. A boot id that cannot be read is a cut by itself only where no IOMMU is allowed, and a custody
/// mark of another kind than this boot's stop mark is a cut either way.
///
/// Where no IOMMU is allowed and the boot's id is read, an early tenure stands under the stop mark of its boot,
/// which a kill leaves, and the standing release then leaves the device bound. Where the release ran and
/// refused under that mark, the mark and the device are no cut: `kill_run`
/// prints `CUSTODY` with both facts and exits 0 behind a signalled unit that ended. The release refused under
/// the mark where its refusal is the release's word and [`UNPROVEN_STOP`], the cell's own refusal of a mark of
/// this boot, alone or with [`NODE_LATE`], the diagnostic of the bound node, behind it, and with no other
/// text: a refusal that only repeats what
/// `kill_run`'s own read of the mark returned, such as one error of both reads, is none. A release that did not run,
/// or that failed for another cause, is a cut under that mark too, and so is the mark itself beside each of
/// them and beside a release that answered that the device is released: the mark is no cut beside that one
/// refusal alone. `CUSTODY` states `released` as the release
/// answered, and null where it did not run. It clears no mark, so the next bind waits for the host's next boot.
/// A mark of another kind stays a cut. `kill_run` reads the mark twice through [`marked`], the second time
/// where no IOMMU is allowed and the boot's id is read, and a mark that stands and does not read at the second
/// read is a read that failed and no absent mark: it is a cut, beside a release that answered that the device
/// is released too. An error of the first read is no cut beside that one refusal only where it is the refusal
/// of this boot's mark; a first read that failed for another cause stays a cut there. Between the two reads
/// `kill_run` runs the thread's [`MARKED`] hook, which holds nothing unless a case installed one.
pub(crate) fn kill_run<S: Signals, R>(
    base: &Base,
    held: &std::fs::File,
    units: S,
    clock: &mut dyn FnMut() -> Option<u64>,
    own: impl FnOnce() -> Result<R, String>,
    custody: (Option<&str>, bool),
    out: &mut dyn Write,
) -> i32
where
    R: FnOnce(&str, u64, &mut Vec<u8>) -> (Result<(), String>, Option<(u64, u64)>),
{
    kill_by(base, held, units, clock, (compared, own), custody, out)
}

pub(crate) fn kill_by<S: Signals, R>(
    base: &Base,
    held: &std::fs::File,
    units: S,
    clock: &mut dyn FnMut() -> Option<u64>,
    (compared, own): (
        impl FnOnce(&Path, Option<&str>) -> Result<(), String>,
        impl FnOnce() -> Result<R, String>,
    ),
    (boot, no_iommu): (Option<&str>, bool),
    out: &mut dyn Write,
) -> i32
where
    R: FnOnce(&str, u64, &mut Vec<u8>) -> (Result<(), String>, Option<(u64, u64)>),
{
    use std::os::unix::fs::MetadataExt;
    let _said = super::super::cell::said::Deferred::begin();
    let base = &Base {
        state: commands::pinned(held),
        ..base.clone()
    };
    let state = match held.metadata() {
        Ok(meta) => (meta.dev(), meta.ino()),
        Err(error) => {
            return failed(&format!("{}: {:?}", Reader::name("STATE"), error.kind()));
        }
    };
    let killed = RefCell::new(Killed::default());
    let (freed, released) = (RefCell::new(None), RefCell::new(Vec::new()));
    let mut killing = Killing {
        units,
        killed: &killed,
    };
    let (cycle, unstood) = match commands::alone(base, clock) {
        Err(why) => (None, Some(why)),
        Ok(cycle) => {
            // One read of the identity record under the lock serves the comparison and the choice of the path.
            let admitted = identified(&base.state, base).and_then(|identity| {
                compared(&base.state, identity.as_deref())?;
                Ok((identity, own()?))
            });
            let (identity, release) = match admitted {
                Ok(admitted) => admitted,
                Err(why) => return usage(&why),
            };
            match identity {
                Some(serial) => {
                    let noting = |limit: u64| {
                        let (answer, held) = release(&serial, limit, &mut released.borrow_mut());
                        let answered = answer.is_ok();
                        *freed.borrow_mut() = Some(answer);
                        (answered, held)
                    };
                    let stopped = commands::stopped(base, state, &mut killing, clock, noting);
                    (Some(cycle), stopped.err())
                }
                None => {
                    let why = NO_IDENTITY;
                    let waited = window(clock, base.limit_s)
                        .and_then(|limit| ended(base, state, &mut killing, (&mut *clock, limit)));
                    if matches!(waited, Ok(false))
                        && killed.borrow().units.is_empty()
                        && commands::custody_exit(2, &base.state, boot, no_iommu) == 2
                    {
                        return usage(why);
                    }
                    let cut = match waited {
                        Ok(_) => format!("{why}: kill released nothing"),
                        Err(error) => format!("{why}; {error}"),
                    };
                    (Some(cycle), Some(cut))
                }
            }
        }
    };
    let killed = killed.into_inner();
    let mark = match marked(&base.state, boot.unwrap_or("")) {
        Err(mark) => Some(mark),
        Ok(()) if boot.is_none() && no_iommu => Some("the host's boot id is unreadable".to_owned()),
        Ok(()) => None,
    };
    MARKED.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook();
        }
    });
    // The second read goes through the typed read of the first: a mark that does not read there is a read
    // that failed, and no absent mark.
    let again = (boot.filter(|_| no_iommu)).map(|boot| marked(&base.state, boot));
    let own = matches!(&again, Some(Err(mark)) if mark == UNPROVEN_STOP);
    drop(cycle);
    let freed: Option<Result<(), String>> = freed.into_inner();
    let mut lines = Vec::new();
    let kills = killed.units.iter().try_for_each(|unit| {
        let line = json!({"unit": unit, "signal": "SIGKILL"}).to_string();
        tagged(&mut lines, "KILL", &line)
    });
    lines.extend(released.into_inner());
    let custody = match own {
        true => {
            let line = json!({
                "stop_mark": "this boot",
                "released": freed.as_ref().map(Result::is_ok),
                "next_bind": "the host's next boot",
            });
            tagged(&mut lines, "CUSTODY", &line.to_string())
        }
        false => Ok(()),
    };
    let written = (kills.and(custody))
        .and_then(|()| out.write_all(&lines))
        .and_then(|()| out.flush());
    let unsaid = (written.err()).map(|error| format!("standard output: {:?}", error.kind()));
    // This boot's mark accounts for a device that a release left bound only where the release ran and refused
    // under that mark: its refusal is the release's word and the mark's own text, alone or with the diagnostic
    // of the bound node behind it, and with no other text.
    let under_mark = |why: &str| {
        let refused = why.strip_prefix("release: ");
        let behind = refused.and_then(|refused| refused.strip_prefix(UNPROVEN_STOP));
        own && behind.is_some_and(|behind| behind.is_empty() || behind == NODE_LATE)
    };
    let refused = matches!(&freed, Some(Err(why)) if under_mark(why));
    let unfreed = match &freed {
        Some(Ok(())) => None,
        Some(Err(_)) if refused => None,
        Some(Err(_)) => Some("the device was not released"),
        None => Some("the device's release did not run"),
    };
    // The mark is no cut beside that refusal alone: beside a release that answered that the device is
    // released, that did not run or that failed for another cause, a mark of this boot is a cut as any other,
    // at whichever of the two reads it stood. Beside that refusal the mark's own refusal alone is waived: a
    // read of the mark that failed for another cause stays a cut.
    let standing = mark.or_else(|| again.and_then(Result::err));
    let waived = |mark: &String| refused && mark == UNPROVEN_STOP;
    let custody = [
        unfreed.map(str::to_owned),
        (standing.filter(|mark| !waived(mark)))
            .map(|mark| format!("a custody mark stands: {mark}")),
    ];
    let cuts = [
        unstood,
        (killed.units.is_empty()).then(|| "kill found no unit of the cycle to signal".to_owned()),
        (killed.live != Some(0)).then(|| "a unit stayed live behind the signal".to_owned()),
        unsaid,
    ];
    let cuts: Vec<String> = (cuts.into_iter().chain(custody)).flatten().collect();
    for why in &cuts {
        told(format_args!("{why}"));
    }
    i32::from(!cuts.is_empty())
}

#[test]
#[ignore = "needs a cell: root, a bound EBS volume whose owner a gated start launched and the KESTRIKE_CELL_* variables of the usage text"]
fn kill() {
    commands::run(kill_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound, a state directory of this cell alone, the KESTRIKE_CELL_* variables of the usage text and the instant and stream variables the gated start was given"]
fn fill() {
    commands::run(fill_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound behind a kill, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text; a cycle runs it at most once behind one start"]
fn reuse() {
    commands::run(reuse_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound behind a kill or that successor_start took over, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text, with KESTRIKE_CELL_TAKEOVER where the start was given a takeover's form"]
fn check() {
    commands::run(check_command);
}
