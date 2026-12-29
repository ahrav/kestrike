//! Recipe-free cases search the reachable states of `quint/payload.qnt`. Each control's recipe ends in the violation of
//! one conjunct of the model's `safety`.
//!
//! Invariants:
//!
//! - WHOLE-SEARCH: a case with no recipe binds `BOUND` to 0. The model then counts no step, and the search ends once it
//!   has visited every reachable state.
//! - LAST-STEP: a control's recipe reaches its violation at its last action, and its case holds that trace's length.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "payload_tests.rs"]
mod tests;

type Settings = &'static [(&'static str, &'static str)];
type Parts = &'static [&'static [&'static str]];
type Control = (
    &'static str,
    &'static str,
    Settings,
    Parts,
    &'static [forms::Mutation],
);

const FAMILY_NAME: &str = "payload";
/// The default instance allows one upload, one crash, and one restart.
const CONSTANTS: Settings = &[
    ("BOUND", "0"),
    ("TENURES", "2"),
    ("FILLS", "1"),
    ("BESIDE", "false"),
    ("LAYOUT", "\"partial\""),
];
const WHOLE: (&str, &str) = ("LAYOUT", "\"whole\"");
const BESIDE: Settings = &[("BESIDE", "true")];
const SHARED: Settings = &[WHOLE];
const REUSED: Settings = &[("FILLS", "2"), WHOLE];
const REUSED_BESIDE: Settings = &[("FILLS", "2"), ("BESIDE", "true"), WHOLE];
const INHERITED: Settings = &[("TENURES", "3"), WHOLE];
const INHERITED_BESIDE: Settings = &[("TENURES", "3"), ("BESIDE", "true"), WHOLE];
const BROAD: Settings = &[("TENURES", "3"), ("FILLS", "2"), WHOLE];
const REPLACED: Settings = &[("FILLS", "2"), ("LAYOUT", "\"replace\"")];

const WITNESSES: [(&str, Settings); 16] = [
    ("witnessPublished", &[]),
    ("witnessRecovered", &[]),
    ("witnessLandedUnchecked", &[]),
    ("witnessAlteredGivenBack", &[]),
    ("witnessRekeyedBetweenTags", &[]),
    ("witnessRevokedBetweenTags", &[]),
    ("witnessLostBetweenTags", &[]),
    ("witnessCancelledBetweenTags", &[]),
    ("witnessMovedBeforeRepeat", &[]),
    ("witnessHeadedUncertified", &[]),
    ("witnessBesideUnchecked", BESIDE),
    ("witnessBesideFellBack", BESIDE),
    ("witnessPassOutlivesUpload", REUSED),
    ("witnessHeadedInherited", INHERITED),
    ("witnessOmittedInstalled", INHERITED),
    ("witnessPieceAheadOfRefusal", INHERITED),
];

const DURABLE: &[&str] = &["evict(OLD)", "writeBlock", "flushLog", "reuse(OLD)"];
const CERTIFIED: &[&str] = &[
    "evict(OLD)",
    "writeBlock",
    "flushLog",
    "askEnd",
    "answer",
    "reuse(OLD)",
];
const ONE: &[&str] = &["begin(1, 0)"];
const ONE_APART: &[&str] = &["begin(1, 1)"];
const TWO: &[&str] = &["begin(2, 0)"];
const SENT: &[&str] = &["receive(sentFrame(1, 0))"];
const SENT_LAST: &[&str] = &["receive(sentFrame(1, 1))"];
const ALTERED: &[&str] = &["receive(alteredBody(1, 0))"];
const ALTERED_LAST: &[&str] = &["receive(alteredBody(1, 1))"];
const MISWORDED: &[&str] = &["receive(wrongWord(1, 0))"];
const CHECKED: &[&str] = &["settle(1, 0, true)"];
const CHECKED_LAST: &[&str] = &["settle(1, 1, true)"];
const LOGGED: &[&str] = &["writeBlock", "flushLog"];
const LOST: &[&str] = &["crash", "cease(0, false, Set())"];
const KEPT: &[&str] = &["crash", "cease(1, false, Set())"];
const UNREAD: &[&str] = &["recover(Set(), 0, 0)"];
const READ: &[&str] = &["recover(Set(), 1, 0)"];
/// Recovery treats the row of `OLD` as damaged and skips its installation.
const OMITTED: &[&str] = &["recover(Set(OLD), 0, 0)"];
const PAGE_ENDED: &[&str] = &["land(1, FIRST, false)", "terminal(1, 1)"];
const PUBLISHED: &[&str] = &["publish(1)"];

const HIT: &str = "HitReturnsItsOwnBytes";
const ACK: &str = "AckBehindBodyTag";
const ONCE: &str = "OneCommandAClaim";
const PLACE: &str = "PlaceWaitsForTerminals";
const PACKET: &str = "PacketWaitsForBothHands";
const FAILED: &str = "FailedCheckEndsUpload";
const ENTRY: &str = "EntryHoldsCheckedBytes";
const PAGE: &str = "FirstPageInOrder";
const LISTED: &str = "ListedIsProven";
const RULED: &str = "AuthorityAtSubmit";
const MOVED: &str = "MovedSessionEndsUpload";
const NAMED: &str = "UncheckedOverNoNamed";

macro_rules! written {
    ($u:literal, $f:literal) => {
        &[
            concat!("submit(", $u, ", ", $f, ")"),
            concat!("settle(", $u, ", ", $f, ", true)"),
            concat!("land(", $u, ", ", $f, ", false)"),
            concat!("terminal(", $u, ", ", $f, ")"),
        ]
    };
}
macro_rules! landed {
    ($f:literal) => {
        &[
            concat!("submit(1, ", $f, ")"),
            concat!("land(1, ", $f, ", false)"),
        ]
    };
}
macro_rules! headed {
    ($u:literal) => {
        &[
            concat!("firstPage(", $u, ")"),
            concat!("land(", $u, ", FIRST, false)"),
            concat!("terminal(", $u, ", FIRST)"),
        ]
    };
}

#[rustfmt::skip]
const FILLED: Parts = &[
    ONE, SENT, written!("1", "0"), &["acknowledge(1, 0)"], SENT_LAST, written!("1", "1"), &["acknowledge(1, 1)"],
    headed!("1"), PUBLISHED,
];
#[rustfmt::skip]
const REFUSED: Parts = &[
    CERTIFIED, ONE, ALTERED, landed!("0"), &["settle(1, 0, false)", "terminal(1, 0)", "giveBack(1)"],
];
#[rustfmt::skip]
const REFILLED: Parts = &[
    TWO, &["receive(sentFrame(2, 0))"], written!("2", "0"), &["receive(sentFrame(2, 1))"], written!("2", "1"),
    headed!("2"), &["publish(2)"],
];
#[rustfmt::skip]
const CHECKED_OVER_OMITTED: Parts = &[LOST, OMITTED, ONE, SENT, CHECKED, landed!("0"), LOST, UNREAD];
#[rustfmt::skip]
const REPLACED_AND_REUSED: Parts = &[
    ONE, SENT, CHECKED, &["submit(1, 0)", "land(1, 0, false)", "terminal(1, 0)"], SENT_LAST, CHECKED_LAST,
    &["submit(1, 1)", "land(1, 1, false)", "terminal(1, 1)"], headed!("1"), PUBLISHED, LOGGED, &["reuse(OLD)"], TWO,
    &["receive(sentFrame(2, 1))"],
];

#[rustfmt::skip]
const RUNS: [(&str, Settings, &[Parts], &str); 12] = [
    ("fill-ends-well", &[], &[&[CERTIFIED], FILLED, &[LOGGED]],
        "st.index == Set(1) and st.flushed == 2 and hit(1)"),
    ("fill-recovered", &[],
        &[&[CERTIFIED], FILLED, &[LOGGED, &["crash", "cease(2, false, Set())", "recover(Set(), 2, 0)"]]],
        "st.tenure == 2 and st.index == Set(1) and hit(1)"),
    ("first-page-lands-behind-a-cancel", &[],
        &[&[CERTIFIED, ONE, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"),
            &["firstPage(1)", "end(1)", "land(1, FIRST, false)"]]],
        "upload(1).stage == \"ended\" and st.pages.get(at(1, FIRST)).id == 1 and not(listings.contains(1))"),
    ("altered-body-landed", &[], &[REFUSED],
        "st.holders == Set() and upload(1).stage == \"gone\" and st.pages.get(at(1, 0)).body == MADE"),
    ("places-of-a-refused-upload-filled", REUSED, &[REFUSED, REFILLED], "st.index == Set(2) and hit(2)"),
    ("failed-fill-keeps-the-debt", REUSED,
        &[&[DURABLE, ONE, ALTERED, &["settle(1, 0, false)", "giveBack(1)"], TWO, &["receive(sentFrame(2, 0))",
            "settle(2, 0, true)", "submit(2, 0)"]]],
        "st.freed > certain and not(upload(2).ahead) and pending(command(2, 0)) and not(command(2, 0).owed)"),
    ("altered-body-landed-at-a-crash", &[], &[&[CERTIFIED, ONE, ALTERED, landed!("0"), KEPT, READ]],
        "st.tenure == 2 and st.index == Set() and st.pages.get(at(1, 0)).body == MADE"),
    ("one-place-of-two-used-again", &[],
        &[&[DURABLE, ONE, SENT_LAST, CHECKED_LAST, landed!("1"), KEPT, UNREAD]],
        "st.index == Set(OLD) and pageOf(OLD, FIRST).id == OLD and not(ownBytes(OLD, 0)) and not(handed(OLD, 0))"),
    ("both-halves-of-a-REPLACE-lost", REPLACED,
        &[REPLACED_AND_REUSED, &[&["settle(2, 1, true)", "submit(2, 1)", "land(2, 1, false)"], KEPT, UNREAD]],
        "st.index == Set(OLD) and pageOf(OLD, FIRST).id == OLD and not(ownBytes(OLD, 0)) and not(handed(OLD, 0))"),
    ("certified-end-taken-without-an-answer", &[],
        &[&[&["evict(OLD)", "writeBlock", "flushLog", "askEnd", "crash", "cease(1, true, Set())"], READ]],
        "st.index == Set() and st.record.ends.get(1) == 1 and tailsOf(1) == Set(1)"),
    ("omitted-entry-read", INHERITED, &[CHECKED_OVER_OMITTED],
        "st.tenure == 3 and st.index == Set(OLD) and not(hit(OLD)) and not(ownBytes(OLD, 0))"),
    ("beside-first-page-landed-at-a-crash", BESIDE,
        &[&[CERTIFIED, ONE, ALTERED, landed!("0"), ALTERED_LAST, landed!("1"), &["land(1, FIRST, false)"], KEPT, READ]],
        "st.index == Set() and st.pages.get(3).id == 1 and st.pages.get(at(1, 0)).body == MADE"),
];

const UNSUMMED: forms::Mutation = (
    "    body == MADE or Set(ANY, body).contains(pageOf(o, FIRST).sums.get(f))",
    "    true",
);
const UNIDENTIFIED: forms::Mutation = ("Set(ANY, o).contains(pageOf(o, FIRST).id)", "true");
const EXCLUSION_ALONE: &[forms::Mutation] = &[
    UNIDENTIFIED,
    UNSUMMED,
    (
        "nondet damaged = st.record.rows.powerset().oneOf()",
        "nondet damaged = st.record.rows.powerset().filter(d => d == Set()).oneOf()",
    ),
    (
        "nondet one = tailsOf(1).oneOf()",
        "nondet one = tailsOf(1).filter(i => i >= endOf(1)).oneOf()",
    ),
    (
        "nondet two = tailsOf(2).oneOf()",
        "nondet two = tailsOf(2).filter(i => i >= endOf(2)).oneOf()",
    ),
];
const IDENTITY_AND_CHECKSUM_ALONE: &[forms::Mutation] = &[
    QUEUED,
    UNSETTLED,
    UNCLEARED,
    (
        "  pure val ALTERED = MADE\n",
        "  pure val ALTERED = PLAIN\n",
    ),
];
const EXCLUDED: &str = "val excluded = end <= st.flushed";
const QUEUED: forms::Mutation = (EXCLUDED, "val excluded = true");
const OWN: &str = "val own = not(inherited)";
const UNCLEARED: forms::Mutation = (OWN, "val own = true");
const UNSETTLED: forms::Mutation = ("val settled = st.freed <= certain", "val settled = true");
const EQUAL: &str = "val equal = g.word == sum";
const UNCOMPARED: forms::Mutation = (EQUAL, "val equal = true");
const RULING: &str = "val ruled = stands(u)";
const SCANNED: forms::Mutation = (
    "val live = found.exclude(removed)",
    "val live = found.union(UPLOADS.filter(u => u <= FILLS and identified(u))).exclude(removed)",
);
const ENDED_ALONE: forms::Mutation = (
    "val complete = FRAGS.forall(f => piece(u, f).passed)",
    "val complete = true",
);

#[rustfmt::skip]
const CONTROLS: [Control; 50] = [
    ("acknowledged-behind-the-header-alone", ACK, &[],
        &[CERTIFIED, ONE, ALTERED, &["acknowledge(1, 0)"]],
        &[("val checked = piece(u, f).passed", "val checked = piece(u, f).claimed")]),
    ("first-page-ahead-of-the-bodies-check", PAGE, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)"], SENT_LAST, &["submit(1, 1)", "firstPage(1)"]],
        &[("val proven = FRAGS.forall(f => piece(u, f).passed)", "val proven = true")]),
    ("first-page-ahead-of-the-last-piece", PAGE, &[],
        &[DURABLE, ONE, SENT, CHECKED, SENT_LAST, CHECKED_LAST, &["firstPage(1)"]],
        &[("val whole = FRAGS.forall(f => piece(u, f).sent > 0)", "val whole = true")]),
    ("checksum-taken-from-the-frame", PAGE, &[],
        &[CERTIFIED, ONE, MISWORDED, &["submit(1, 0)"], CHECKED, SENT_LAST, &["submit(1, 1)"], CHECKED_LAST,
            &["firstPage(1)"]],
        &[("val sums = FRAGS.mapBy(f => piece(u, f).sum)", "val sums = FRAGS.mapBy(f => piece(u, f).word)"),
            UNCOMPARED]),
    ("header-s-word-uncompared", LISTED, &[],
        &[CERTIFIED, ONE, MISWORDED, written!("1", "0"), SENT_LAST, written!("1", "1"), headed!("1"), PUBLISHED],
        &[UNCOMPARED]),
    ("packet-back-at-the-body-s-check", PACKET, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)"], CHECKED],
        &[("val written = not(writing(s, k))", "val written = true")]),
    ("packet-back-at-the-terminal-alone", PACKET, &[],
        &[CERTIFIED, ONE, ALTERED, landed!("0"), &["terminal(1, 0)"]],
        &[("val checked = not(checking(s, k))", "val checked = true")]),
    ("packet-back-at-a-cancel", PACKET, &[],
        &[CERTIFIED, ONE, ALTERED, &["end(1)"]],
        &[("val back = written and checked",
            "val back = written and checked or s.uploads.get(k._1).stage == \"ended\"")]),
    ("failed-check-leaves-the-upload-open", FAILED, &[],
        &[CERTIFIED, ONE, ALTERED, &["submit(1, 0)", "settle(1, 0, false)"], SENT_LAST],
        &[("else ended(read, t)", "else tidy(read)")]),
    ("failed-upload-begins-again", FAILED, &[],
        &[CERTIFIED, ONE, ALTERED, &["settle(1, 0, false)", "giveBack(1)"], ONE, SENT],
        &[("upload(u).stage == \"none\", current", "Set(\"none\", \"gone\").contains(upload(u).stage), current")]),
    ("header-s-tag-unread", ONCE, &[],
        &[CERTIFIED, ONE, &["receive(alteredHeader(1, 0))", "submit(1, 1)"]],
        &[("val tagged = m.whole and upload(m.id).moved != \"key\"", "val tagged = upload(m.id).moved != \"key\"")]),
    ("repeat-admitted-on-a-claimed-place", ONCE, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)"], ALTERED, &["submit(1, 0)"]],
        &[("val unclaimed = not(g.claimed)", "val unclaimed = true")]),
    ("place-claimed-behind-the-submit", ONCE, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)"]],
        &[("{...g, claimed: true, due: g.due + 1,", "{...g, claimed: false, due: g.due + 1,")]),
    ("frame-of-another-upload-claimed", ACK, REUSED,
        &[CERTIFIED, ONE, &["end(1)", "giveBack(1)"], TWO, SENT, &["settle(2, 0, true)", "acknowledge(2, 0)"]],
        &[("val same = m.id == t", "val same = true")]),
    ("check-of-another-upload-taken", ACK, REUSED,
        &[CERTIFIED, ONE, SENT, &["end(1)", "giveBack(1)"], TWO, &["receive(alteredBody(2, 0))"], CHECKED,
            &["acknowledge(2, 0)"]],
        &[("val same = u == t", "val same = true"), UNCOMPARED]),
    ("submit-asks-no-authority", RULED, &[],
        &[CERTIFIED, ONE, SENT, &["rekey", "submit(1, 0)"]], &[(RULING, "val ruled = true")]),
    ("repeat-of-a-submit-asks-no-authority", RULED, &[],
        &[CERTIFIED, ONE, SENT, &["refuse(1, 0)", "lose", "submit(1, 0)"]],
        &[(RULING, "val ruled = stands(u) or piece(u, f).tried")]),
    ("first-page-asks-no-authority", RULED, &[],
        &[CERTIFIED, ONE, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"), &["revoke", "firstPage(1)"]],
        &[("val headed = stands(u)", "val headed = true")]),
    ("listing-asks-no-authority", "AuthorityAtListing", &[],
        &[CERTIFIED, ONE, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"), headed!("1"), &["rekey"], PUBLISHED],
        &[("val listed = stands(u)", "val listed = true")]),
    ("second-read-asks-no-session", MOVED, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)", "rekey"], CHECKED],
        &[("val keyed = upload(t).moved != \"key\"", "val keyed = true")]),
    ("second-read-asks-no-revocation", MOVED, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)", "revoke"], CHECKED],
        &[("val unrevoked = upload(t).moved != \"record\"", "val unrevoked = true")]),
    ("second-read-asks-no-ownership", MOVED, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)", "lose"], CHECKED],
        &[("val held = st.owned", "val held = true")]),
    ("places-back-at-a-deadline", PLACE, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)", "end(1)", "giveBack(1)"]],
        &[("val quiet = PARTS.forall(p => not(pending(command(u, p))))", "val quiet = true")]),
    ("start-ahead-of-the-ended-owner-s-writes", PLACE, INHERITED,
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)", "crash"], READ],
        &[("tick, st.phase == \"ceased\",", "tick, Set(\"down\", \"ceased\").contains(st.phase),")]),
    ("listed-ahead-of-a-terminal", ENTRY, &[],
        &[CERTIFIED, ONE, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"), &["firstPage(1)"], PUBLISHED],
        &[("val written = PARTS.forall(p => command(u, p).step == \"done\")", "val written = true")]),
    ("eviction-queued-and-checksum-unasked", HIT, &[],
        &[&["evict(OLD)", "reuse(OLD)"], ONE, SENT_LAST, CHECKED_LAST, landed!("1"), LOST, UNREAD],
        &[QUEUED, UNSUMMED]),
    ("eviction-in-the-drive-s-cache-and-checksum-unasked", HIT, &[],
        &[&["evict(OLD)", "writeBlock", "reuse(OLD)"], ONE, SENT_LAST, CHECKED_LAST, landed!("1"), LOST, UNREAD],
        &[(EXCLUDED, "val excluded = end <= st.written"), UNSUMMED]),
    ("eviction-queued-under-a-body-made-to-match", HIT, &[],
        &[&["evict(OLD)", "reuse(OLD)"], ONE, ALTERED_LAST, landed!("1"), LOST, UNREAD],
        &[QUEUED, UNSETTLED]),
    ("piece-ahead-over-an-uncertified-eviction", NAMED, &[],
        &[DURABLE, ONE, SENT_LAST, &["submit(1, 1)"]], &[UNSETTLED]),
    ("uncertified-eviction-s-object-served", HIT, &[],
        &[DURABLE, ONE, ALTERED_LAST, landed!("1"), KEPT, UNREAD], &[UNSETTLED]),
    ("end-raised-by-an-unanswered-write", NAMED, &[],
        &[DURABLE, &["askEnd"], ONE, SENT_LAST, &["submit(1, 1)"]],
        &[("def certain: int = larger(st.record.ends.get(st.tenure), st.record.cut)",
            "def certain: int = records.map(r => larger(r.ends.get(st.tenure), r.cut)).fold(0, (a, b) => larger(a, b))")]),
    ("damage-below-the-end-read-as-the-tail", HIT, &[],
        &[CERTIFIED, ONE, ALTERED_LAST, landed!("1"), KEPT, UNREAD],
        &[("val floor = larger(st.record.ends.get(s), st.record.cut)", "val floor = st.record.cut")]),
    ("debt-cleared-by-a-failed-fill", NAMED, REUSED,
        &[DURABLE, ONE, ALTERED, &["settle(1, 0, false)", "giveBack(1)"], TWO,
            &["receive(sentFrame(2, 0))", "submit(2, 0)"]],
        &[("val debt = st.freed", "val debt = 0")]),
    ("REPLACE-s-old-half-uncertified", NAMED, REPLACED,
        &[ONE, SENT, CHECKED, &["submit(1, 0)", "land(1, 0, false)", "terminal(1, 0)"], SENT_LAST, CHECKED_LAST,
            &["submit(1, 1)", "land(1, 1, false)", "terminal(1, 1)"], headed!("1"), PUBLISHED, LOGGED, &["reuse(OLD)"],
            TWO, &["receive(sentFrame(2, 1))", "submit(2, 1)"]],
        &[UNSETTLED]),
    ("piece-ahead-under-another-tenure-s-record", NAMED, INHERITED,
        &[LOST, OMITTED, ONE, ALTERED, &["submit(1, 0)"]], &[UNCLEARED]),
    ("omitted-entry-served-over-a-piece-ahead", HIT, INHERITED,
        &[LOST, OMITTED, ONE, ALTERED, landed!("0"), LOST, UNREAD], &[UNCLEARED]),
    ("empty-index-taken-for-a-cleared-record", NAMED, INHERITED,
        &[LOST, OMITTED, ONE, ALTERED, &["submit(1, 0)"]], &[(OWN, "val own = not(inherited) or st.index == Set()")]),
    ("reach-ended-by-the-first-Publish-alone", NAMED, BROAD,
        &[CERTIFIED, ONE, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"), headed!("1"), PUBLISHED, LOGGED,
            &["crash", "cease(2, false, Set())"], READ, &["askPublish(Set(1))", "answer"], TWO,
            &["receive(sentFrame(2, 0))", "submit(2, 0)"]],
        &[(OWN, "val own = st.record.by == st.tenure")]),
    ("omitted-entry-read-with-checksum-unasked", HIT, INHERITED, CHECKED_OVER_OMITTED, &[UNSUMMED]),
    ("start-finds-records-by-a-scan", "EntryIsNamed", &[],
        &[CERTIFIED, ONE, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"), headed!("1"), KEPT, READ],
        &[SCANNED]),
    ("start-serves-a-made-first-page-by-a-scan", HIT, SHARED,
        &[CERTIFIED, ONE_APART, ALTERED, landed!("0"), ALTERED_LAST, landed!("1"), KEPT, READ], &[SCANNED]),
    ("beside-failed-upload-listed-by-a-scan", FAILED, BESIDE,
        &[CERTIFIED, ONE, ALTERED, landed!("0"), SENT_LAST, landed!("1"),
            &["land(1, FIRST, false)", "settle(1, 0, false)"], KEPT, READ],
        &[SCANNED]),
    ("beside-published-by-the-terminals-alone", LISTED, BESIDE,
        &[CERTIFIED, ONE, SENT, landed!("0"), &["terminal(1, 0)"], SENT_LAST, landed!("1"), PAGE_ENDED, PUBLISHED],
        &[ENDED_ALONE]),
    ("beside-altered-body-served-by-the-terminals-alone", HIT, BESIDE,
        &[CERTIFIED, ONE, ALTERED, landed!("0"), &["terminal(1, 0)"], SENT_LAST, landed!("1"), PAGE_ENDED, PUBLISHED],
        &[ENDED_ALONE]),
    ("beside-Publish-names-a-written-record", LISTED, BESIDE,
        &[CERTIFIED, ONE, SENT, landed!("0"), &["terminal(1, 0)"], SENT_LAST, landed!("1"), PAGE_ENDED,
            &["askPublish(Set())"]],
        &[("val rows = st.index",
            "val rows = st.index.union(UPLOADS.filter(u => PARTS.forall(p => command(u, p).step == \"done\")))")]),
    ("beside-word-uncompared-behind-its-check", LISTED, BESIDE,
        &[CERTIFIED, ONE, MISWORDED, CHECKED, landed!("0"), &["terminal(1, 0)"], SENT_LAST, landed!("1"), PAGE_ENDED,
            CHECKED_LAST, PUBLISHED],
        &[(EQUAL, "val equal = command(t, FIRST).step == \"none\" or g.word == sum")]),
    ("beside-page-rides-in-a-fill-that-fell-back", PAGE, BESIDE,
        &[DURABLE, ONE, SENT, CHECKED, &["submit(1, 0)"], SENT_LAST, CHECKED_LAST, &["submit(1, 1)"]],
        &[("val rides = BESIDE and upload(u).ahead", "val rides = BESIDE")]),
    ("beside-page-ahead-of-the-last-piece", PAGE, BESIDE,
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)"]],
        &[("val last = FRAGS.forall(o => o == f or piece(u, o).sent > 0)", "val last = true")]),
    ("beside-page-in-a-command-of-its-own", PAGE, BESIDE,
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)"], SENT_LAST, &["submit(1, 1)"]],
        &[("val carrier = f", "val carrier = NONE")]),
    ("completed-write-lost-from-the-drive-s-cache", HIT, REUSED,
        &[CERTIFIED, ONE, ALTERED, landed!("0"), &["settle(1, 0, false)", "terminal(1, 0)", "giveBack(1)"], TWO,
            &["receive(sentFrame(2, 0))", "submit(2, 0)", "settle(2, 0, true)", "land(2, 0, true)", "terminal(2, 0)",
                "receive(sentFrame(2, 1))"],
            written!("2", "1"), headed!("2"), &["publish(2)"], LOGGED,
            &["crash", "cease(2, false, Set(at(1, 0)))", "recover(Set(), 2, 0)"]],
        &[]),
];

fn named(name: String) -> CaseFields {
    forms::declaration(FAMILY_NAME, name)
}

fn owned(mutations: &[forms::Mutation]) -> Vec<(String, String)> {
    let pair = |&(old, new): &forms::Mutation| (old.to_owned(), new.to_owned());
    mutations.iter().map(pair).collect()
}

fn searched(
    name: &str,
    invariant: &str,
    settings: Settings,
    mutations: &[forms::Mutation],
) -> Result<Case, Refusal> {
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        mutations: owned(mutations),
        ..named(format!("{FAMILY_NAME}-{name}"))
    })?;
    forms::settled(case, settings)
}

fn control(&(name, invariant, settings, parts, mutations): &Control) -> Result<Case, Refusal> {
    let recipe: Vec<String> = parts.concat().into_iter().map(String::from).collect();
    let steps = recipe.len();
    let mut settings = settings.to_vec();
    let bound = steps.to_string();
    settings.push(("BOUND", &bound));
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(steps + 1)),
        mutations: owned(mutations),
        recipe,
        ..named(format!("{FAMILY_NAME}-control-{name}"))
    })?;
    forms::settled(case, &settings)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let alone = IDENTITY_AND_CHECKSUM_ALONE;
    let mut cases = vec![
        forms::typecheck(FAMILY_NAME)?,
        searched("small-safety", "safety", &[], &[])?,
        searched("small-beside-safety", "safety", BESIDE, &[])?,
        searched("inherited-safety", "safety", INHERITED, &[])?,
        searched("inherited-beside-safety", "safety", INHERITED_BESIDE, &[])?,
        searched("replace-safety", "safety", REPLACED, &[])?,
        searched("safety", "safety", BROAD, &[])?,
        searched("beside-safety", "safety", REUSED_BESIDE, &[])?,
        searched("exclusion-alone", HIT, REUSED, EXCLUSION_ALONE)?,
        searched("identity-and-checksum-alone", HIT, REUSED, alone)?,
    ];
    for (witness, settings) in WITNESSES {
        cases.push(forms::settled(
            forms::reach(FAMILY_NAME, witness)?,
            settings,
        )?);
    }
    for (name, settings, parts, outcome) in RUNS {
        let recipe = parts.concat().concat();
        let name = format!("{FAMILY_NAME}-run-{name}");
        for case in forms::directed(FAMILY_NAME, &name, &recipe, outcome)? {
            cases.push(forms::settled(case, settings)?);
        }
    }
    for row in &CONTROLS {
        cases.push(control(row)?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        let bindings = forms::bindings(CONSTANTS, case);
        forms::framed(case, source, FAMILY_NAME, &bindings, grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
