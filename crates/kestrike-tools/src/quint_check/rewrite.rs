//! `quint/rewrite.qnt` models in-place rewrites of published objects.
//!
//! WHOLE-SEARCH: search cases set `BOUND` to 0 to explore every reachable state.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "rewrite_tests.rs"]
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

const FAMILY_NAME: &str = "rewrite";
const CONSTANTS: Settings = &[
    ("BOUND", "0"),
    ("TENURES", "2"),
    ("FILLS", "0"),
    ("READ", "Set(1)"),
    ("HITS", "2"),
    ("LIMIT", "1"),
    ("COMMANDS", "1"),
    ("FOLLOWS", "false"),
    ("CLOSES", "\"decision\""),
    ("DRIVE", "\"whole\""),
    ("DISABLE", "true"),
];
const BOTH: (&str, &str) = ("READ", "Set(1, 2)");
const BOTH_KEYS: Settings = &[BOTH];
const FILLED: Settings = &[("FILLS", "1")];
const THIRD: Settings = &[("TENURES", "3"), ("HITS", "1")];
const TORN: Settings = &[("DRIVE", "\"torn\"")];
const TWO: (&str, &str) = ("COMMANDS", "2");
const IN_TWO: Settings = &[TWO];
const FOLLOWED: Settings = &[("FOLLOWS", "true")];
const FOLLOWED_IN_TWO: Settings = &[TWO, FOLLOWED[0]];
const IN_TWO_FILLED: Settings = &[TWO, ("FILLS", "1")];
const WIDE: Settings = &[("DRIVE", "\"wide\"")];
const FROM_THE_SUBMIT_ON: Settings = &[("CLOSES", "\"submit\"")];

#[rustfmt::skip]
const SEARCHES: [(&str, &str, Settings); 16] = [
    ("safety", "safety", &[]),
    ("third-tenure-safety", "safety", THIRD),
    ("fill-safety", "safety", &[("TENURES", "1"), ("FILLS", "1"), ("HITS", "1")]),
    ("both-keys-safety", "safety", &[BOTH, ("TENURES", "1"), ("HITS", "1")]),
    ("two-rewrites-safety", "safety", &[BOTH, ("TENURES", "1"), ("HITS", "1"), ("LIMIT", "2")]),
    ("torn-any-drive", "anyDrive", TORN),
    ("wide-any-drive", "anyDrive", WIDE),
    ("broad-third-tenure-safety", "safety", &[("TENURES", "3"), ("FILLS", "1"), ("HITS", "1")]),
    ("broad-both-keys-safety", "safety", &[BOTH, ("HITS", "1")]),
    ("asking-hit-safety", "safety", FOLLOWED),
    ("asking-hit-third-tenure-safety", "safety", &[FOLLOWED[0], ("TENURES", "3"), ("HITS", "1")]),
    ("two-commands-safety", "safety", FOLLOWED_IN_TWO),
    ("two-commands-third-tenure-safety", "safety", &[TWO, ("TENURES", "3"), ("HITS", "1")]),
    ("two-commands-fill-safety", "safety", &[TWO, ("TENURES", "1"), ("FILLS", "1"), ("HITS", "1")]),
    ("two-commands-torn-any-drive", "anyDrive", &[TWO, TORN[0]]),
    ("two-commands-wide-any-drive", "anyDrive", &[TWO, WIDE[0]]),
];

const ASKED: &[&str] = &["ask(1, 1)"];
const ASKED_TOO: &[&str] = &["ask(2, 1)"];
const HALF: &[&str] = &["read(1, false, false, 0)"];
const DECIDED: &[&str] = &["read(1, true, true, 1)"];
const OPEN: &[&str] = &["submit(1)"];
const GIVEN_UP: &[&str] = &["giveUp(1)"];
const SENT: &[&str] = &["ask(1, 1)", HALF[0], DECIDED[0], OPEN[0]];
const FIRST_HALF: &[&str] = &["land(1, 0)"];
const GATHERING: &[&str] = &["read(1, false, true, 2)"];
const GATHERED: &[&str] = &["read(1, true, false, 0)"];
const FIRST_SENT: &[&str] = &["ask(1, 1)", GATHERING[0], GATHERED[0], OPEN[0]];
const BOTH_SENT: &[&str] = &["ask(1, 1)", GATHERING[0], GATHERED[0], OPEN[0], OPEN[0]];
const FIRST_WELL: &[&str] = &["land(1, 0)", "endWell(1, 0)"];
const SECOND_WELL: &[&str] = &["land(1, 1)", "endWell(1, 1)"];
const CUT: &[&str] = &["cut(1)"];
const ANSWERED: &[&str] = &["answer(1)"];
const WELL: &[&str] = &["land(1, 0)", "land(1, 1)", "endWell(1, 0)"];
const ERROR: &[&str] = &["endBadly(1, 0, \"error\")"];
const SHORT: &[&str] = &["endBadly(1, 0, \"short\")"];
const LATE: &[&str] = &["deadline(1)"];
const GONE: &[&str] = &["maintain(FIRST)"];
const BACK: &[&str] = &["flush", "giveBack(FIRST)"];
const SECOND_LEFT: &[&str] = &["evict(SECOND)", "flush", "giveBack(SECOND)"];
const FILLED_BEHIND: &[&str] = &["fill(2, 1, true)", "publish"];
const FILLED_BESIDE: &[&str] = &["fill(1, 2, true)", "publish"];
const RESET: &[&str] = &["stop(\"reset\", 0)"];
const KILL: &[&str] = &["stop(\"kill\", 0)"];
const WARM: &[&str] = &["open(\"warm\", Set())"];
const COLD: &[&str] = &["open(\"cold\", Set())"];
const OTHER_BYTES: &[&str] = &["alter(1, 1, JUNK)", "land(1, 1)"];
const OTHER_FIRST: &[&str] = &["alter(1, 0, JUNK)", "land(1, 0)"];
const GET: &[&str] = &["ask(1, 1)", HALF[0], "read(1, true, false, 0)"];

const MISSED: &str = "st.index == Set(SECOND) and st.failed == Set(1)";
const REPLACED: &str =
    "st.index == Set(object(2, 3, 1)) and ListedObjectLiesWhole and st.doubted == Set()";
const STANDS: &str =
    "st.index == Set(FIRST, SECOND) and ListedObjectLiesWhole and st.doubted == Set()";

#[rustfmt::skip]
const RUNS: [(&str, Settings, Parts, &str); 37] = [
    ("ends-well", &[], &[SENT, WELL],
     "st.index == Set(FIRST, SECOND) and st.ended == Set() and rewrite(1) == NO_REWRITE"),
    ("open-read-ends-first", &[],
     &[ASKED, ASKED_TOO, HALF, DECIDED, ASKED, &["read(2, true, false, 0)"], OPEN],
     "rewrite(1).stage == \"open\" and hit(1).stage == \"waiting\" and hit(1).waited == 1"),
    ("given-up-beside-an-open-read-then-the-held-hit-reads", &[],
     &[ASKED, ASKED_TOO, HALF, DECIDED, ASKED, GIVEN_UP, &["release(1)"]],
     "hit(1).stage == \"reading\" and hit(2).stage == \"reading\" and rewrite(1) == NO_REWRITE and st.flying == Set()"),
    ("decided-again-behind-a-give-up", &[],
     &[ASKED, ASKED_TOO, HALF, DECIDED, ASKED, GIVEN_UP, &["release(1)"], HALF, DECIDED],
     "rewrite(1).stage == \"decided\" and rewrite(1).slots == 1"),
    ("held-hit-goes-on", &[], &[SENT, ASKED, WELL, &["release(1)"]], "hit(1).stage == \"reading\""),
    ("reset-between-two-blocks-then-warm", &[], &[SENT, FIRST_HALF, RESET, WARM], STANDS),
    ("reset-between-two-blocks-then-cold", FILLED, &[SENT, FIRST_HALF, RESET, COLD, FILLED_BEHIND], REPLACED),
    ("object-of-an-earlier-tenure", THIRD, &[RESET, WARM, SENT, FIRST_HALF, RESET, WARM],
     "st.tenure == 3 and st.index == Set(FIRST, SECOND) and ListedObjectLiesWhole and st.doubted == Set()"),
    ("kill-puts-other-bytes-on-the-second-block", &[], &[SENT, FIRST_HALF, KILL, OTHER_BYTES, WARM, GET, GONE], MISSED),
    ("kill-puts-another-record-on-the-place", &[],
     &[SENT, KILL, &["alter(1, 0, 2)", "alter(1, 1, 2)", "land(1, 0)", "land(1, 1)"], WARM, ASKED, HALF, GONE], MISSED),
    ("error-lands-late-and-its-removal-is-lost", &[], &[SENT, ERROR, GONE, OTHER_BYTES, RESET, WARM, GET, GONE], MISSED),
    ("failed-record-is-read-ahead-of-its-removal", &[], &[SENT, ERROR, GET],
     "hit(1) == NO_HIT and st.index.contains(FIRST) and st.due == Set(FIRST) and st.failed == Set(1)"),
    ("held-hit-ends-behind-the-deadline", &[], &[SENT, ASKED, LATE, GONE, &["release(1)"]],
     "hit(1) == NO_HIT and rewrite(1).stage == \"overdue\""),
    ("short-end-then-the-place-used-behind-the-next-start", FILLED,
     &[SENT, FIRST_HALF, SHORT, GONE, &["flush"], RESET, WARM, FILLED_BEHIND],
     "st.index == Set(object(2, 3, 1)) and ListedObjectLiesWhole"),
    ("INVALIDATE-meanwhile-then-the-place-used-again", FILLED,
     &[SENT, &["invalidate(FIRST)", "flush"], WELL, &["giveBack(FIRST)"], FILLED_BEHIND], REPLACED),
    ("eviction-meanwhile-then-an-error", &[], &[SENT, &["evict(FIRST)", "flush"], ERROR],
     "st.leaving == Set(FIRST) and st.failed == Set(1)"),
    ("authority-lost-meanwhile", &[], &[SENT, &["lose(\"authority\")"], WELL, RESET, WARM], STANDS),
    ("success-behind-the-deadline-beside-a-successor", FILLED,
     &[SENT, LATE, GONE, &["flush"], SECOND_LEFT, FILLED_BESIDE, WELL],
     "st.index == Set(object(1, 3, 2)) and st.failed == Set(1) and st.leaving == Set(FIRST)"),
    ("torn-first-block-is-missed", TORN,
     &[SENT, RESET, &["open(\"warm\", st.flying.filter(a => a.block == 0))"], ASKED, HALF, GONE], MISSED),
    ("torn-second-block-is-missed", TORN,
     &[SENT, RESET, &["open(\"warm\", st.flying.filter(a => a.block == 1))"], GET, GONE], MISSED),
    ("unit-across-two-places-costs-the-neighbour", &[WIDE[0], BOTH],
     &[SENT, FIRST_HALF, RESET, &["open(\"warm\", st.flying)", "ask(1, 2)"], HALF, &["maintain(SECOND)"]],
     "st.index == Set(FIRST) and st.failed == Set(2)"),
    ("asking-hit-hands-out-behind-the-terminal", FOLLOWED, &[SENT, WELL, ANSWERED],
     "asker(1) == NO_ASKER and st.lost == \"none\" and st.index.contains(FIRST) and st.failed == Set()"),
    ("asking-hit-ends-with-no-byte-behind-an-INVALIDATE", FOLLOWED, &[SENT, &["invalidate(FIRST)"], WELL, ANSWERED],
     "asker(1) == NO_ASKER and st.index == Set(SECOND) and st.broken == Set()"),
    ("asking-hit-cancelled-then-the-deadline-ends-the-hold", FOLLOWED,
     &[SENT, ASKED, &["leave(1)"], LATE, GONE, &["release(1)"]],
     "hit(1) == NO_HIT and asker(1) == NO_ASKER and rewrite(1).stage == \"overdue\" and st.index == Set(SECOND)"),
    ("two-commands-end-in-the-other-order", IN_TWO, &[BOTH_SENT, ASKED, SECOND_WELL, FIRST_WELL, &["release(1)"]],
     "hit(1).stage == \"reading\" and st.ended == Set() and rewrite(1) == NO_REWRITE"),
    ("one-command-ends-ahead-of-the-other-s-submit", IN_TWO, &[FIRST_SENT, FIRST_WELL, OPEN, SECOND_WELL],
     "st.index == Set(FIRST, SECOND) and st.ended == Set() and rewrite(1) == NO_REWRITE"),
    ("first-command-fails-and-the-second-ends-well", IN_TWO,
     &[BOTH_SENT, &["endBadly(1, 0, \"error\")"], SECOND_WELL, GONE, OTHER_FIRST, RESET, WARM, ASKED, HALF, GONE],
     MISSED),
    ("second-command-fails-and-the-first-lands-later", IN_TWO,
     &[BOTH_SENT, &["endBadly(1, 1, \"short\")"], FIRST_WELL, GONE],
     "st.index == Set(SECOND) and st.failed == Set(1) and st.flying.size() == 1 and rewrite(1) == NO_REWRITE"),
    ("first-command-fails-ahead-of-the-second-s-submit", IN_TWO,
     &[FIRST_SENT, &["endBadly(1, 0, \"error\")"], CUT, GONE],
     "st.index == Set(SECOND) and st.failed == Set(1) and rewrite(1) == NO_REWRITE"),
    ("INVALIDATE-between-the-submits-then-the-place-used-again", IN_TWO_FILLED,
     &[FIRST_SENT, &["invalidate(FIRST)"], CUT, FIRST_WELL, BACK, FILLED_BEHIND], REPLACED),
    ("authority-lost-between-the-submits", IN_TWO, &[FIRST_SENT, &["lose(\"authority\")"], CUT, FIRST_WELL, RESET, WARM],
     STANDS),
    ("one-command-over-its-deadline", IN_TWO, &[BOTH_SENT, ASKED, FIRST_WELL, LATE, GONE, &["release(1)"]],
     "hit(1) == NO_HIT and rewrite(1).stage == \"overdue\" and rewrite(1).slots == 1 and st.index == Set(SECOND)"),
    ("reset-between-the-submits-then-warm", IN_TWO, &[FIRST_SENT, FIRST_HALF, RESET, WARM], STANDS),
    ("second-command-refused-and-the-record-stays", IN_TWO,
     &[FIRST_SENT, ASKED, CUT, FIRST_WELL, &["release(1)"]],
     "hit(1).stage == \"reading\" and rewrite(1) == NO_REWRITE and st.failed == Set() and st.due == Set() and st.index == Set(FIRST, SECOND) and ListedObjectLiesWhole"),
    ("new-hit-waits-through-the-second-read", IN_TWO,
     &[ASKED, GATHERING, ASKED_TOO, GATHERED, OPEN, OPEN, FIRST_WELL, SECOND_WELL, &["release(2)"]],
     "hit(2).stage == \"reading\" and st.ended == Set() and rewrite(1) == NO_REWRITE"),
    ("second-read-fails-its-check-and-the-rewrite-goes", IN_TWO,
     &[BOTH_SENT, KILL, OTHER_BYTES, WARM, ASKED, GATHERING, ASKED_TOO, GATHERED, GONE, &["release(2)"]],
     "st.index == Set(SECOND) and st.failed == Set(1) and rewrite(1) == NO_REWRITE and hit(2) == NO_HIT"),
    ("given-up-ahead-of-the-second-piece", IN_TWO,
     &[ASKED, GATHERING, ASKED_TOO, GIVEN_UP, GATHERED, &["release(2)"]],
     "hit(1) == NO_HIT and hit(2).stage == \"reading\" and rewrite(1) == NO_REWRITE and st.index.contains(FIRST)"),
];

const BYTES: &str = "RewriteChangesNoByte";
const NAMES: &str = "RewriteNamesNothingAnew";
const PLACE: &str = "OpenPlaceGoesToNobody";
const LEAVES: &str = "FailedRecordLeaves";
const DEADLINE: &str = "DeadlineIsNoEnd";
const WHOLE: &str = "ListedObjectLiesWhole";
const AGAIN: &str = "AuthorityIsReadAgain";
const ALONE: &str = "RewriteIsAlone";

const BAD: &str = "val bad = true";
const HELD: &str = "failed: s.failed.union(Set(e.place))";
const UNHELD: &str = "failed: s.failed";
const OVERDUE: &str = "quiet({...lost(over, e), out:";
const RULED: &str = "val ruled = st.lost == \"none\"";
const GOES_ON: &str = "val goesOn = st.lost == \"none\"";
const UNSENT: &str = "val waits = Set(\"gathering\", \"decided\").contains(rewrite(p).stage)";
const LISTED: &str = "val listed = st.index.contains(e)";
const STANDS_AGAIN: &str = "val stands = st.lost == \"none\" and st.index.contains(e)";
const AT_THE_FIRST_END: forms::Mutation = ("val last = r.over == commands", "val last = true");

macro_rules! unread {
    ($rule:literal, $what:literal) => {
        concat!(
            "val ",
            $rule,
            " = Set(\"none\", \"",
            $what,
            "\").contains(st.lost)"
        )
    };
}

#[rustfmt::skip]
const CONTROLS: [Control; 52] = [
    ("source-read-in-part", BYTES, &[], &[ASKED, DECIDED, OPEN], &[("val whole = at == 1", "val whole = true")]),
    ("buffer-back-ahead-of-the-terminal", BYTES, &[], &[SENT, &["alter(1, 1, JUNK)"]],
     &[("val loose = false", "val loose = true")]),
    ("rewrite-takes-an-identity-of-its-own", NAMES, &[], &[SENT],
     &[("sent: c + 1}), out:", "sent: c + 1}), issued: st.issued + 1, out:")]),
    ("rewrite-journals-its-record-anew", NAMES, &[], &[SENT, WELL],
     &[("val held = withRewrite(st, p,",
        "val held = withRewrite({...st, queue: st.queue.append({gone: Set(), new: Set(r.entry)})}, p,")]),
    ("place-freed-at-an-INVALIDATE", PLACE, &[], &[SENT, &["invalidate(FIRST)"], BACK],
     &[("val idle = not(atDrive(rewrite(e.place)))",
        "val idle = not(atDrive(rewrite(e.place))) or st.barred.contains(e.id)")]),
    ("place-freed-at-an-eviction", PLACE, &[], &[SENT, &["evict(FIRST)"], BACK],
     &[("st.index.contains(e), st' = left(st, e)}",
        "st.index.contains(e), st' = withRewrite(left(st, e), e.place, NO_REWRITE)}")]),
    ("place-freed-at-a-loss-of-the-authority", PLACE, &[],
     &[SENT, &["evict(FIRST)", "flush", "lose(\"authority\")", "giveBack(FIRST)"]],
     &[("st' = {...st, lost: what}", "st' = {...st, lost: what, rewrites: PLACES.mapBy(_ => NO_REWRITE)}")]),
    ("failed-record-stays-listed", LEAVES, &[], &[SENT, ERROR], &[(BAD, "val bad = false")]),
    ("failed-record-leaves-the-index-alone", LEAVES, &[], &[SENT, ERROR, GONE],
     &[("val gone = left(st, e)", "val gone = {...left(st, e), queue: st.queue}")]),
    ("short-end-taken-for-a-success", LEAVES, &[], &[SENT, FIRST_HALF, SHORT],
     &[(BAD, "val bad = end != \"short\"")]),
    ("failed-place-given-out-again", "FailedPlaceStaysHeld", &[], &[SENT, ERROR, GONE, BACK], &[(HELD, UNHELD)]),
    ("failed-rewrite-lands-over-a-successor", WHOLE, FILLED,
     &[SENT, ERROR, GONE, BACK, FILLED_BEHIND, &["land(1, 1)"]], &[(HELD, UNHELD)]),
    ("failed-record-decided-again", "FailedRecordIsNoSource", &[], &[SENT, ERROR, ASKED, HALF, DECIDED],
     &[("val unmarked = not(st.failed.contains(e.place))", "val unmarked = true")]),
    ("late-completion-removes-the-successor", "SuccessorIsUntouched", FILLED,
     &[SENT, SECOND_LEFT, FILLED_BESIDE, ERROR, GONE],
     &[("val exact = s.index.filter(x => x == e)", "val exact = s.index.filter(x => x.key == e.key)")]),
    ("deadline-taken-for-an-end", DEADLINE, &[], &[SENT, LATE, BACK],
     &[(OVERDUE, "quiet({...left(withRewrite(st, p, NO_REWRITE), e), out:")]),
    ("buffer-back-at-the-deadline", DEADLINE, &[], &[SENT, LATE],
     &[(OVERDUE, "quiet({...loosened(lost(over, e), e), out:")]),
    ("decided-ahead-of-the-slot", "NoHitWaitsForASlot", &[],
     &[ASKED, HALF, &["read(1, true, true, 0)"], ASKED], &[("val decides = asks and room == COMMANDS", "val decides = asks")]),
    ("give-up-keeps-its-slot", "SlotGoesBack", &[], &[ASKED, HALF, DECIDED, GIVEN_UP],
     &[("val kept = 0", "val kept = rewrite(p).slots")]),
    ("given-up-behind-the-submit", ALONE, &[], &[SENT, GIVEN_UP, ASKED],
     &[(UNSENT, "val waits = Set(\"gathering\", \"decided\", \"open\").contains(rewrite(p).stage)")]),
    ("decided-again-while-a-hit-waits", "HitWaitsForOneRewrite", &[],
     &[SENT, ASKED, WELL, ASKED_TOO, &["read(2, false, false, 0)", "read(2, true, true, 1)"]],
     &[("val unawaited = waitsFor(e.place) == Set()", "val unawaited = true")]),
    ("hits-wait-from-the-submit-on", "NoReadStartsBehindTheDecision", FROM_THE_SUBMIT_ON,
     &[ASKED, HALF, DECIDED, ASKED], &[]),
    ("submit-ahead-of-an-open-read-s-end", ALONE, &[], &[ASKED, ASKED_TOO, HALF, DECIDED, OPEN],
     &[("val alone = readsOf(p) == Set()", "val alone = true")]),
    ("hit-reads-beside-the-rewrite", ALONE, &[], &[SENT, ASKED],
     &[("Set(\"gathering\", \"decided\", \"open\", \"overdue\") else", "Set(\"decided\") else")]),
    ("submit-asks-no-close", AGAIN, &[], &[ASKED, HALF, DECIDED, &["lose(\"close\")"], OPEN],
     &[(RULED, unread!("ruled", "close"))]),
    ("submit-asks-no-authority", AGAIN, &[], &[ASKED, HALF, DECIDED, &["lose(\"authority\")"], OPEN],
     &[(RULED, unread!("ruled", "authority"))]),
    ("submit-asks-no-grant", AGAIN, &[], &[ASKED, HALF, DECIDED, &["lose(\"grant\")"], OPEN],
     &[(RULED, unread!("ruled", "grant"))]),
    ("submit-asks-no-revocation", AGAIN, &[], &[ASKED, HALF, DECIDED, &["invalidate(FIRST)"], OPEN],
     &[(LISTED, "val listed = true")]),
    ("rewrite-lands-over-a-successor", WHOLE, FILLED,
     &[ASKED, HALF, DECIDED, &["evict(FIRST)"], BACK, FILLED_BEHIND, OPEN, &["land(1, 1)"]],
     &[(LISTED, "val listed = true")]),
    ("held-hit-asks-no-close", AGAIN, &[], &[SENT, ASKED, &["lose(\"close\")"], WELL, &["release(1)"]],
     &[(GOES_ON, unread!("goesOn", "close"))]),
    ("held-hit-asks-no-authority", AGAIN, &[], &[SENT, ASKED, &["lose(\"authority\")"], WELL, &["release(1)"]],
     &[(GOES_ON, unread!("goesOn", "authority"))]),
    ("held-hit-asks-no-grant", AGAIN, &[], &[SENT, ASKED, &["lose(\"grant\")"], WELL, &["release(1)"]],
     &[(GOES_ON, unread!("goesOn", "grant"))]),
    ("held-hit-asks-no-revocation", AGAIN, &[], &[SENT, ASKED, &["invalidate(FIRST)"], WELL, &["release(1)"]],
     &[("val still = st.index.contains(e)", "val still = true")]),
    ("asking-hit-asks-no-revocation", AGAIN, FOLLOWED, &[SENT, &["invalidate(FIRST)"], WELL, ANSWERED],
     &[(STANDS_AGAIN, "val stands = st.lost == \"none\"")]),
    ("asking-hit-asks-no-authority", AGAIN, FOLLOWED, &[SENT, &["lose(\"authority\")"], WELL, ANSWERED],
     &[(STANDS_AGAIN, "val stands = Set(\"none\", \"authority\").contains(st.lost) and st.index.contains(e)")]),
    ("rewrites-past-their-limit", "RewritesAreFew", BOTH_KEYS,
     &[ASKED, HALF, DECIDED, &["ask(1, 2)"], HALF, DECIDED],
     &[("val few = PLACES.filter(p => rewrite(p).stage != \"none\").size() < LIMIT", "val few = true")]),
    ("rewrite-ahead-of-a-waiting-fill", "RewriteYieldsToFills", FILLED,
     &[SECOND_LEFT, &["fill(2, 2, false)"], ASKED, HALF, DECIDED],
     &[("val yields = st.filling.stage != \"waits\"", "val yields = true")]),
    ("record-s-identity-unasked", "HitReturnsItsOwnBytes", &[],
     &[SENT, KILL, &["alter(1, 0, 2)", "land(1, 0)"], WARM, ASKED, HALF],
     &[("val named = byte == e.id", "val named = true")]),
    ("block-s-checksum-unasked", "RestartServesWholeOrMisses", &[], &[SENT, KILL, OTHER_BYTES, WARM],
     &[("val summed = byte == e.id", "val summed = true")]),
    ("writes-outlive-the-next-connect", WHOLE, &[("FILLS", "1"), ("DISABLE", "false")],
     &[SENT, RESET, COLD, FILLED_BEHIND, &["land(1, 1)"]], &[]),
    ("drive-tears-a-block", WHOLE, TORN,
     &[SENT, RESET, &["open(\"warm\", st.flying.filter(a => a.block == 1))"]], &[]),
    ("drive-updates-two-places-as-one", WHOLE, WIDE, &[SENT, RESET, &["open(\"warm\", st.flying)"]], &[]),
    ("buffers-back-at-the-first-end", BYTES, IN_TWO, &[BOTH_SENT, FIRST_WELL, &["alter(1, 1, JUNK)"]], &[AT_THE_FIRST_END]),
    ("place-back-at-the-first-end", PLACE, IN_TWO, &[BOTH_SENT, FIRST_WELL, &["evict(FIRST)"], BACK], &[AT_THE_FIRST_END]),
    ("place-of-two-commands-lands-over-a-successor", WHOLE, IN_TWO_FILLED,
     &[BOTH_SENT, FIRST_WELL, &["evict(FIRST)"], BACK, FILLED_BEHIND, &["land(1, 1)"]], &[AT_THE_FIRST_END]),
    ("second-submit-refused-behind-the-first", "NoCommandIsLeftBehind", IN_TWO, &[ASKED, &["read(1, false, true, 1)"], GATHERED, OPEN, CUT],
     &[("val decides = asks and room == COMMANDS", "val decides = asks and room > 0")]),
    ("first-command-s-error-forgotten", LEAVES, IN_TWO, &[BOTH_SENT, &["endBadly(1, 0, \"error\")"], SECOND_WELL],
     &[("val marks = r.bad and r.stage == \"open\"", "val marks = false")]),
    ("unsent-second-command-costs-the-record", "UnsentCostsNoRecord", IN_TWO, &[FIRST_SENT, CUT, FIRST_WELL],
     &[("val spoils = r.bad", "val spoils = true")]),
    ("first-buffer-back-ahead-of-the-second-read", BYTES, IN_TWO, &[FIRST_SENT],
     &[("bytes: rewrite(e.place).bytes.set(1, byte)}", "bytes: NO_REWRITE.bytes.set(1, byte)}")]),
    ("second-piece-unchecked", BYTES, IN_TWO,
     &[BOTH_SENT, KILL, OTHER_BYTES, WARM, ASKED, GATHERING, GATHERED, OPEN, OPEN],
     &[("if (not(passes(e, at, byte)))", "if (not(passes(e, at, byte)) and not(source))")]),
    ("new-hits-read-beside-the-second-read", "NoReadStartsBehindTheDecision", IN_TWO, &[ASKED, GATHERING, ASKED_TOO],
     &[("Set(\"gathering\", \"decided\", \"open\", \"overdue\") else", "Set(\"decided\", \"open\", \"overdue\") else")]),
    ("second-submit-asks-no-authority", AGAIN, IN_TWO, &[FIRST_SENT, &["lose(\"authority\")"], OPEN],
     &[(RULED, "val ruled = st.lost == \"none\" or c > 0")]),
    ("second-submit-asks-no-revocation", AGAIN, IN_TWO, &[FIRST_SENT, &["invalidate(FIRST)"], OPEN],
     &[(LISTED, "val listed = st.index.contains(e) or c > 0")]),
];

fn stepped(
    name: String,
    invariant: &str,
    settings: Settings,
    parts: Parts,
) -> Result<CaseFields, Refusal> {
    let recipe: Vec<String> = parts.concat().into_iter().map(String::from).collect();
    let bound = recipe.len().to_string();
    let mut settings = settings.to_vec();
    settings.push(("BOUND", &bound));
    let case = Case::try_from(CaseFields {
        invariant: Some(invariant.into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(recipe.len() + 1)),
        recipe,
        ..forms::declaration(FAMILY_NAME, name)
    })?;
    Ok(forms::settled(case, &settings)?.fields().clone())
}

fn temporal(name: &str, property: &str) -> CaseFields {
    CaseFields {
        temporal: Some(property.into()),
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
    }
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?];
    for (name, invariant, settings) in SEARCHES {
        let search = Case::try_from(CaseFields {
            invariant: Some(invariant.into()),
            ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
        })?;
        cases.push(forms::settled(search, settings)?);
    }
    cases.push(Case::try_from(temporal("progress", "progress"))?);
    cases.push(Case::try_from(temporal("hold-ends", "holdEnds"))?);
    for (name, property) in [
        ("two-commands-progress", "progress"),
        ("two-commands-hold-ends", "holdEnds"),
    ] {
        cases.push(forms::settled(
            Case::try_from(temporal(name, property))?,
            &[TWO, FOLLOWED[0], ("HITS", "1")],
        )?);
    }
    for (name, settings, parts, outcome) in RUNS {
        let name = format!("{FAMILY_NAME}-reach-{name}");
        let run = stepped(name, "unreached", settings, parts)?;
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for (name, invariant, settings, parts, mutations) in CONTROLS {
        let name = format!("{FAMILY_NAME}-control-{name}");
        let changed = |&(old, new): &forms::Mutation| (old.to_owned(), new.to_owned());
        cases.push(Case::try_from(CaseFields {
            mutations: mutations.iter().map(changed).collect(),
            ..stepped(name, invariant, settings, parts)?
        })?);
    }
    let starved = Case::try_from(CaseFields {
        expected: Expected::Violation,
        ..temporal(
            "control-most-read-object-is-never-written-again",
            "progress",
        )
    })?;
    cases.push(forms::settled(starved, FROM_THE_SUBMIT_ON)?);
    let unending = "val waits = Set(\"gathering\", \"decided\").contains(rewrite(p).stage) and readsOf(p) == Set()";
    cases.push(Case::try_from(CaseFields {
        expected: Expected::Violation,
        mutations: vec![(UNSENT.into(), unending.into())],
        ..temporal("control-no-count-ends-the-hold", "holdEnds")
    })?);
    let outlives = Case::try_from(CaseFields {
        expected: Expected::Violation,
        mutations: vec![("val drops = x.source".into(), "val drops = false".into())],
        ..temporal("control-rewrite-outlives-its-second-read", "progress")
    })?;
    cases.push(forms::settled(outlives, &[TWO, ("HITS", "1")])?);
    let tied = "val counts = asker(p).stage == \"holding\"";
    let bound = Case::try_from(CaseFields {
        expected: Expected::Violation,
        mutations: vec![("val counts = true".into(), tied.into())],
        ..temporal("control-deadline-goes-with-the-asking-hit", "holdEnds")
    })?;
    cases.push(forms::settled(bound, FOLLOWED)?);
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
    argv: |case, quint, directory, port, _| match case.fields().temporal.as_deref() {
        Some(property) => {
            let main = format!("{FAMILY_NAME}Case");
            Ok(forms::temporal_argv(
                quint, directory, port, &main, property, None,
            ))
        }
        None => forms::instance_argv(case, quint, directory, port, FAMILY_NAME),
    },
    binds_traces: Traces::None,
};
