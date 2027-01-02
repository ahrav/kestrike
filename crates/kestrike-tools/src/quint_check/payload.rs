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
    ("NAMED", "\"row\""),
    ("KEYED", "false"),
];
const WHOLE: (&str, &str) = ("LAYOUT", "\"whole\"");
const BLOCK: (&str, &str) = ("NAMED", "\"block\"");
const BESIDE: Settings = &[("BESIDE", "true")];
const SHARED: Settings = &[WHOLE];
const REUSED: Settings = &[("FILLS", "2"), WHOLE];
const REUSED_BESIDE: Settings = &[("FILLS", "2"), ("BESIDE", "true"), WHOLE];
const INHERITED: Settings = &[("TENURES", "3"), WHOLE];
const INHERITED_BESIDE: Settings = &[("TENURES", "3"), ("BESIDE", "true"), WHOLE];
const MISREAD: Settings = &[("TENURES", "3"), WHOLE, BLOCK];
const MISREAD_BESIDE: Settings = &[("TENURES", "3"), ("BESIDE", "true"), WHOLE, BLOCK];
const MISREAD_KEYED: Settings = &[("TENURES", "3"), WHOLE, BLOCK, ("KEYED", "true")];
const BROAD: Settings = &[("TENURES", "3"), ("FILLS", "2"), WHOLE];
const REPLACED: Settings = &[("FILLS", "2"), ("LAYOUT", "\"replace\"")];

const WITNESSES: [(&str, Settings); 18] = [
    ("witnessPublished", &[]),
    ("witnessRecovered", &[]),
    ("witnessLandedUnchecked", &[]),
    ("witnessAlteredGivenBack", &[]),
    ("witnessRekeyedBetweenTags", &[]),
    ("witnessRevokedBetweenTags", &[]),
    ("witnessLostBetweenTags", &[]),
    ("witnessCancelledBetweenTags", &[]),
    ("witnessMovedBeforeRepeat", &[]),
    ("witnessHeldForItsSuffix", MISREAD),
    ("witnessHeldForItsPublish", INHERITED),
    ("witnessHeldForTheEnd", &[]),
    ("witnessBesideUnchecked", BESIDE),
    ("witnessBesideFellBack", BESIDE),
    ("witnessPassOutlivesUpload", REUSED),
    ("witnessHeadedInherited", INHERITED),
    ("witnessPublishKeepsASuffix", INHERITED),
    ("witnessOpenedBehindARaise", MISREAD),
];

const FLUSHED: &[&str] = &["evict(OLD)", "writeBlock", "flushLog"];
const CERTIFIED: &[&str] = &[
    "evict(OLD)",
    "writeBlock",
    "flushLog",
    "askEnd",
    "answer",
    "reuse(OLD)",
];
const ONE: &[&str] = &["begin(1, 0, true)"];
const ONE_APART: &[&str] = &["begin(1, 1, true)"];
const ONE_CHECKED_FIRST: &[&str] = &["begin(1, 0, false)"];
const TWO: &[&str] = &["begin(2, 0, true)"];
const SENT: &[&str] = &["receive(sentFrame(1, 0))"];
const SENT_LAST: &[&str] = &["receive(sentFrame(1, 1))"];
const ALTERED: &[&str] = &["receive(alteredBody(1, 0))"];
const ALTERED_LAST: &[&str] = &["receive(alteredBody(1, 1))"];
const MISWORDED: &[&str] = &["receive(wrongWord(1, 0))"];
const SENT_AGAIN: &[&str] = &["resend(sentFrame(1, 0))"];
const REFUTED: &[&str] = &["settle(1, 0, false)"];
const CHECKED: &[&str] = &["settle(1, 0, true)"];
const CHECKED_LAST: &[&str] = &["settle(1, 1, true)"];
const LOGGED: &[&str] = &["writeBlock", "flushLog"];
const LOST: &[&str] = &["crash", "cease(0, false, Set())"];
const KEPT: &[&str] = &["crash", "cease(1, false, Set())"];
const UNREAD: &[&str] = &["recover(Set(), 0, 0)"];
const READ: &[&str] = &["recover(Set(), 1, 0)"];
/// Recovery treats the row of `OLD` as damaged and skips its installation.
const OMITTED: &[&str] = &["recover(Set(OLD), 0, 0)"];
const OPENED: &[&str] = &["openLog", "answer"];
const REPUBLISHED: &[&str] = &["askPublish(Set())", "answer"];
const LEFT: &[&str] = &["leave(OLD)"];
const REUSED_OLD: &[&str] = &["reuse(OLD)"];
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
const NAMED: &str = "HandedOutIsUnnamed";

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
const PASSED: &[&str] = &[
    "begin(1, 0, true)",
    "receive(sentFrame(1, 0))",
    "settle(1, 0, true)",
    "receive(sentFrame(1, 1))",
    "settle(1, 1, true)",
];
const LANDED_LAST: &[&str] = &[
    "submit(1, 0)",
    "submit(1, 1)",
    "firstPage(1)",
    "land(1, 1, false)",
];
#[rustfmt::skip]
const OLD_REPLACED: Parts = &[
    ONE, SENT, CHECKED, &["submit(1, 0)", "land(1, 0, false)", "terminal(1, 0)"], SENT_LAST, CHECKED_LAST,
    &["submit(1, 1)", "land(1, 1, false)", "terminal(1, 1)"], headed!("1"), PUBLISHED, LOGGED,
];
const UNNAMED_OVER_OLD: &str = "st.tenure == 3 and st.index == Set() and pageOf(OLD, FIRST).id == OLD \
    and ownBytes(OLD, 0) and pageOf(OLD, 1).body == bodyOf(1, 1)";

#[rustfmt::skip]
const RUNS: [(&str, Settings, &[Parts], &str); 19] = [
    ("fill-ends-well", &[], &[&[CERTIFIED], FILLED, &[LOGGED]],
        "st.index == Set(1) and st.flushed == 2 and hit(1)"),
    ("fill-recovered", &[],
        &[&[CERTIFIED], FILLED, &[LOGGED, &["crash", "cease(2, false, Set())", "recover(Set(), 2, 0)"]]],
        "st.tenure == 2 and st.index == Set(1) and hit(1)"),
    ("first-page-lands-behind-a-cancel", &[],
        &[&[CERTIFIED, ONE, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"),
            &["firstPage(1)", "end(1)", "land(1, FIRST, false)"]]],
        "upload(1).stage == \"ended\" and st.pages.get(at(1, FIRST)).id == 1 and not(listings.contains(1))"),
    ("place-freed-by-a-false-tag-taken-again", &[],
        &[&[CERTIFIED, ONE, ALTERED, REFUTED, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"), headed!("1"),
            PUBLISHED]],
        "st.index == Set(1) and hit(1) and st.refuted == Set()"),
    ("second-copy-passes-ahead-of-the-first", &[],
        &[&[CERTIFIED, ONE, ALTERED, SENT_AGAIN, landed!("0"), &["terminal(1, 0)"], SENT_LAST, written!("1", "1"),
            headed!("1"), PUBLISHED]],
        "st.index == Set(1) and hit(1) and st.refuted == Set()"),
    ("piece-passes-behind-a-revocation", BESIDE,
        &[&[CERTIFIED, ONE, SENT, CHECKED, landed!("0"), &["terminal(1, 0)"], SENT_LAST, landed!("1"), PAGE_ENDED,
            &["revoke"], CHECKED_LAST, &["acknowledge(1, 1)"]]],
        "isOpen(1) and FRAGS.forall(f => piece(1, f).passed) and not(stands(1)) and not(listings.contains(1))"),
    ("altered-body-landed", &[], &[REFUSED],
        "st.holders == Set() and upload(1).stage == \"gone\" and st.pages.get(at(1, 0)).body == ALTERED"),
    ("places-of-a-refused-upload-filled", REUSED, &[REFUSED, REFILLED], "st.index == Set(2) and hit(2)"),
    ("altered-body-landed-at-a-crash", &[], &[&[CERTIFIED, ONE, ALTERED, landed!("0"), KEPT, READ]],
        "st.tenure == 2 and st.index == Set() and st.pages.get(at(1, 0)).body == ALTERED"),
    ("one-place-of-two-used-again", &[],
        &[&[CERTIFIED, ONE, SENT_LAST, CHECKED_LAST, landed!("1"), KEPT, READ]],
        "st.index == Set() and pageOf(OLD, FIRST).id == OLD and pageOf(OLD, 0).body == bodyOf(1, 1)"),
    ("both-halves-of-a-REPLACE-lost", REPLACED, &[OLD_REPLACED, &[KEPT, UNREAD]],
        "st.index == Set(OLD) and hit(OLD) and ownBytes(OLD, 0)"),
    ("removal-with-no-record-behind-the-Publish", &[],
        &[&[LEFT, REPUBLISHED, REUSED_OLD, ONE, SENT_LAST, CHECKED_LAST, landed!("1"), LOST, UNREAD]],
        "st.index == Set() and pageOf(OLD, FIRST).id == OLD and pageOf(OLD, 0).body == bodyOf(1, 1)"),
    ("certified-end-taken-without-an-answer", &[],
        &[&[&["evict(OLD)", "writeBlock", "flushLog", "askEnd", "crash", "cease(1, true, Set())"], READ]],
        "st.index == Set() and st.record.ends.get(1) == 1 and tailsOf(1) == Set(1)"),
    ("misread-block-holds-every-unit", MISREAD, &[&[KEPT, UNREAD]],
        "st.index == Set() and st.holders == Set() and nameable(OLD) and not(handsOut)"),
    ("misread-block-read-whole-again", MISREAD, &[&[KEPT, UNREAD, KEPT, READ]],
        "st.tenure == 3 and st.index == Set(OLD) and hit(OLD) and ownBytes(OLD, 0) and ownBytes(OLD, 1)"),
    ("misread-block-behind-the-closed-end", MISREAD,
        &[&[KEPT, UNREAD, OPENED, PASSED, LANDED_LAST, KEPT, &["recover(Set(), 0, 1)"]]], UNNAMED_OVER_OLD),
    ("misread-row-behind-the-Publish", INHERITED,
        &[&[LOST, OMITTED, OPENED, REPUBLISHED, PASSED, LANDED_LAST, LOST, UNREAD]], UNNAMED_OVER_OLD),
    ("clean-start-behind-the-Publish-alone", INHERITED,
        &[&[LOST, UNREAD, LEFT, REPUBLISHED, REUSED_OLD, PASSED, LANDED_LAST, LOST, UNREAD]], UNNAMED_OVER_OLD),
    ("beside-first-page-landed-at-a-crash", BESIDE,
        &[&[CERTIFIED, ONE, ALTERED, landed!("0"), ALTERED_LAST, landed!("1"), &["land(1, FIRST, false)"], KEPT, READ]],
        "st.index == Set() and st.pages.get(3).id == 1 and st.pages.get(at(1, 0)).body == ALTERED"),
];

const CLOSED: &str = "val closed = opened";
const UNCLOSED: forms::Mutation = (CLOSED, "val closed = true");
const REPLACING: &str = "val replaced = not(st.holed)";
const UNREPLACED: forms::Mutation = (REPLACING, "val replaced = true");
const CERTAIN: &str = "val certified = end > 0 and end <= certain";
const AT_ITS_FLUSH: forms::Mutation = (CERTAIN, "val certified = end > 0 and end <= st.flushed");
const WITH_NO_RECORD: forms::Mutation = (CERTAIN, "val certified = end <= certain");
const THREE_WAITS_OFF: &[forms::Mutation] =
    &[UNCLOSED, UNREPLACED, (CERTAIN, "val certified = true")];
const EQUAL: &str = "val equal = matches(sum, g.word)";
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
const CONTROLS: [Control; 54] = [
    ("acknowledged-behind-the-header-alone", ACK, &[],
        &[CERTIFIED, ONE, ALTERED, &["acknowledge(1, 0)"]],
        &[("val checked = piece(u, f).passed", "val checked = piece(u, f).claimed")]),
    ("first-page-ahead-of-the-bodies-check", PAGE, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)"], SENT_LAST, &["submit(1, 1)", "firstPage(1)"]],
        &[("val proven = FRAGS.forall(f => piece(u, f).passed)", "val proven = true")]),
    ("first-page-ahead-of-the-last-piece", PAGE, &[],
        &[CERTIFIED, ONE, SENT, CHECKED, SENT_LAST, CHECKED_LAST, &["firstPage(1)"]],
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
        &[CERTIFIED, ONE, ALTERED, landed!("0"), &["settle(1, 0, false)", "terminal(1, 0)", "giveBack(1)"], ONE, SENT],
        &[("upload(u).stage == \"none\", current", "Set(\"none\", \"gone\").contains(upload(u).stage), current")]),
    ("place-of-a-taken-piece-freed", FAILED, &[],
        &[CERTIFIED, ONE, ALTERED, &["submit(1, 0)"], REFUTED, SENT],
        &[("else if (not(tag) and untaken) tidy(", "else if (not(tag)) tidy(")]),
    ("second-copy-taken-unchecked", ACK, &[],
        &[CERTIFIED, ONE, SENT, &["resend(alteredBody(1, 0))", "acknowledge(1, 0)"]],
        &[("unread, untaken, sound,", "unread, untaken,")]),
    ("second-copy-over-a-taken-piece", HIT, &[],
        &[CERTIFIED, ONE, ALTERED, landed!("0"), SENT_AGAIN, &["terminal(1, 0)"], SENT_LAST, written!("1", "1"),
            headed!("1"), PUBLISHED],
        &[("unread, untaken, sound,", "unread, sound,")]),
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
        &[("val same = u == t", "val same = true")]),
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
    ("listing-asks-no-revocation", "AuthorityAtListing", BESIDE,
        &[CERTIFIED, ONE, SENT, CHECKED, landed!("0"), &["terminal(1, 0)"], SENT_LAST, landed!("1"), PAGE_ENDED,
            &["revoke"], CHECKED_LAST, PUBLISHED],
        &[("val listed = stands(u)", "val listed = upload(u).moved != \"key\" and st.owned")]),
    ("listing-asks-no-ownership", "AuthorityAtListing", BESIDE,
        &[CERTIFIED, ONE, SENT, CHECKED, landed!("0"), &["terminal(1, 0)"], SENT_LAST, landed!("1"), PAGE_ENDED,
            &["lose"], CHECKED_LAST, PUBLISHED],
        &[("val listed = stands(u)", "val listed = upload(u).moved == \"none\"")]),
    ("second-read-asks-no-session", MOVED, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)", "rekey"], CHECKED],
        &[("val keyed = upload(t).moved != \"key\"", "val keyed = true")]),
    ("places-back-at-a-deadline", PLACE, &[],
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)", "end(1)", "giveBack(1)"]],
        &[("val quiet = PARTS.forall(p => not(pending(command(u, p))))", "val quiet = true")]),
    ("start-ahead-of-the-ended-owner-s-writes", PLACE, INHERITED,
        &[CERTIFIED, ONE, SENT, &["submit(1, 0)", "crash"], READ],
        &[("tick, st.phase == \"ceased\",", "tick, Set(\"down\", \"ceased\").contains(st.phase),")]),
    ("listed-ahead-of-a-terminal", ENTRY, &[],
        &[CERTIFIED, ONE, SENT, written!("1", "0"), SENT_LAST, written!("1", "1"), &["firstPage(1)"], PUBLISHED],
        &[("val written = PARTS.forall(p => command(u, p).step == \"done\")", "val written = true")]),
    ("fill-ahead-of-the-closed-end", HIT, MISREAD,
        &[KEPT, UNREAD, PASSED, LANDED_LAST, KEPT, READ], &[UNCLOSED]),
    ("own-suffix-asked-and-not-answered", HIT, MISREAD,
        &[KEPT, UNREAD, &["openLog"], PASSED, LANDED_LAST, KEPT, READ],
        &[(CLOSED, "val closed = records.exists(r => r.suffixes.contains(st.tenure))")]),
    ("own-suffix-ahead-of-the-raised-end", HIT, INHERITED,
        &[FLUSHED, KEPT, READ, OPENED, PASSED, LANDED_LAST, KEPT, &["recover(Set(), 0, 1)"]],
        &[("val write = if (raised == st.record.ends) named", "val write = if (true) named")]),
    ("closed-suffix-read-past-its-end", HIT, MISREAD,
        &[KEPT, UNREAD, OPENED, PASSED, LANDED_LAST, KEPT, &["recover(Set(), 1, 1)"]],
        &[("= r.suffixes.exists(v => v > s)", "= false")]),
    ("empty-index-taken-for-a-closed-log", NAMED, MISREAD,
        &[KEPT, UNREAD, ONE], &[(CLOSED, "val closed = opened or st.index == Set()")]),
    ("misread-row-behind-the-own-suffix-alone", HIT, INHERITED,
        &[LOST, OMITTED, OPENED, PASSED, LANDED_LAST, LOST, UNREAD], &[UNREPLACED]),
    ("Publish-asked-and-not-answered", HIT, INHERITED,
        &[LOST, OMITTED, OPENED, &["askPublish(Set())"], PASSED, LANDED_LAST, LOST, UNREAD],
        &[(REPLACING, "val replaced = not(st.holed) or st.asked.by == st.tenure")]),
    ("Publish-that-still-names-the-object", NAMED, INHERITED,
        &[LOST, UNREAD, &["askPublish(Set())"], LEFT, &["answer"], REUSED_OLD, ONE],
        &[("val republished = not(st.record.rows.contains(o)) and",
            "val republished = st.record.by == st.tenure and")]),
    ("eviction-freed-at-its-flush", HIT, &[],
        &[FLUSHED, REUSED_OLD, ONE, SENT_LAST, CHECKED_LAST, landed!("1"), KEPT, UNREAD], &[AT_ITS_FLUSH]),
    ("REPLACE-s-old-half-freed-at-its-flush", HIT, REPLACED,
        &[ONE, SENT, CHECKED, &["submit(1, 0)", "land(1, 0, false)", "terminal(1, 0)"], SENT_LAST, CHECKED_LAST,
            &["submit(1, 1)", "land(1, 1, false)", "terminal(1, 1)"], headed!("1"), PUBLISHED, LOGGED, REUSED_OLD, TWO,
            &["receive(sentFrame(2, 1))", "settle(2, 1, true)", "submit(2, 1)", "land(2, 1, false)"], KEPT, UNREAD],
        &[AT_ITS_FLUSH]),
    ("removal-with-no-record-freed-at-once", HIT, &[],
        &[LEFT, REUSED_OLD, ONE, SENT_LAST, CHECKED_LAST, landed!("1"), LOST, UNREAD], &[WITH_NO_RECORD]),
    ("entry-that-a-load-omits-freed-at-once", HIT, INHERITED,
        &[LOST, UNREAD, LEFT, OPENED, REUSED_OLD, PASSED, LANDED_LAST, LOST, UNREAD], &[WITH_NO_RECORD]),
    ("removal-that-the-start-misread-counted", NAMED, MISREAD,
        &[&["evict(OLD)", "crash", "cease(2, false, Set())"], READ, &["askPublish(Set())"], LEFT, &["answer"],
            REUSED_OLD, ONE],
        &[("i >= st.starts.get(st.tenure) and st.log[i].remove == o", "st.log[i].remove == o")]),
    ("end-raised-by-an-unanswered-write", NAMED, &[],
        &[FLUSHED, &["askEnd"], REUSED_OLD, ONE],
        &[("def certain: int = larger(st.record.ends.get(st.tenure), st.record.cut)",
            "def certain: int = records.map(r => larger(r.ends.get(st.tenure), r.cut)).fold(0, (a, b) => larger(a, b))")]),
    ("damage-below-the-end-read-as-the-tail", HIT, &[],
        &[CERTIFIED, ONE, ALTERED_LAST, landed!("1"), KEPT, UNREAD],
        &[("val floor = larger(st.record.ends.get(s), st.record.cut)", "val floor = st.record.cut")]),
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
        &[(EQUAL, "val equal = command(t, FIRST).step == \"none\" or matches(sum, g.word)")]),
    ("beside-page-rides-in-a-fill-that-fell-back", PAGE, BESIDE,
        &[CERTIFIED, ONE_CHECKED_FIRST, SENT, CHECKED, &["submit(1, 0)"], SENT_LAST, CHECKED_LAST, &["submit(1, 1)"]],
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

/// The deadline of `payload-safety`, in the place of the runner's.
const SAFETY_SECONDS: u64 = 5400;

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
    let mut cases = vec![
        forms::typecheck(FAMILY_NAME)?,
        searched("small-safety", "safety", &[], &[])?,
        searched("small-beside-safety", "safety", BESIDE, &[])?,
        searched("inherited-safety", "safety", INHERITED, &[])?,
        searched("inherited-beside-safety", "safety", INHERITED_BESIDE, &[])?,
        searched("misread-block-safety", "safety", MISREAD, &[])?,
        searched("misread-block-beside-safety", "safety", MISREAD_BESIDE, &[])?,
        searched("replace-safety", "safety", REPLACED, &[])?,
        forms::settled(
            Case::try_from(CaseFields {
                invariant: Some("safety".into()),
                deadline: Some(SAFETY_SECONDS.into()),
                ..named(format!("{FAMILY_NAME}-safety"))
            })?,
            BROAD,
        )?,
        searched("beside-safety", "safety", REUSED_BESIDE, &[])?,
        searched("keyed-read-alone", HIT, MISREAD_KEYED, THREE_WAITS_OFF)?,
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
