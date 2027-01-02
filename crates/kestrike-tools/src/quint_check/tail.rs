//! `quint/tail.qnt` models tail pages that several objects share.

use super::dispatch::Module;
use super::{Case, CaseFields, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;

#[cfg(test)]
#[path = "tail_tests.rs"]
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

const FAMILY_NAME: &str = "tail";
const CONSTANTS: Settings = &[
    ("BOUND", "0"),
    ("TENURES", "2"),
    ("FILLS", "1"),
    ("SHARED", "2"),
    ("SPARE", "0"),
    ("AGAIN", "false"),
    ("NAMED", "\"row\""),
    ("MIXED", "false"),
    ("HITS", "0"),
    ("AHEAD", "false"),
    ("MOVES", "0"),
    ("TWICE", "false"),
];
const PAIR: (&str, &str) = ("FILLS", "2");
const LATER: (&str, &str) = ("TENURES", "3");
const THREE: (&str, &str) = ("SHARED", "3");
const VERSION: (&str, &str) = ("AGAIN", "true");
const BLOCK: (&str, &str) = ("NAMED", "\"block\"");
const BOTH: (&str, &str) = ("NAMED", "\"both\"");
const LEFT_OUT: (&str, &str) = ("NAMED", "\"omitted\"");
const ANY_ROLE: (&str, &str) = ("MIXED", "true");
const READ: (&str, &str) = ("HITS", "1");
const LONE: (&str, &str) = ("SHARED", "1");
const ONE_SPARE: (&str, &str) = ("SPARE", "1");
const THREE_SPARE: (&str, &str) = ("SPARE", "3");
const FIRST: (&str, &str) = ("AHEAD", "true");
const MOVED: (&str, &str) = ("MOVES", "1");
const PLAIN: Settings = &[];
const AHEAD: Settings = &[FIRST];
const AHEAD_UNDER_A_HIT: Settings = &[FIRST, READ];
const AHEAD_AGAIN: Settings = &[FIRST, VERSION];
const AHEAD_TWO: Settings = &[FIRST, PAIR];
const THREE_VERSIONS: Settings = &[FIRST, LONE, ONE_SPARE, PAIR, VERSION];
/// The versions of [`THREE_VERSIONS`], each of which a hit can read.
const VERSIONS_UNDER_A_HIT: Settings = &[FIRST, LONE, ONE_SPARE, PAIR, VERSION, READ];
const NO_FILL: (&str, &str) = ("FILLS", "0");
const DOUBLED: (&str, &str) = ("TWICE", "true");
const MOVES: Settings = &[MOVED];
const MOVES_TWICE: Settings = &[MOVED, DOUBLED];
const TWO: Settings = &[PAIR];
const THIRD: Settings = &[LATER];
const UNDER_A_HIT: Settings = &[READ];
const AGAIN: Settings = &[VERSION];
/// A later version can take the free unit with no row, while the first two objects stand on their tail page.
const ROWLESS: Settings = &[VERSION, ONE_SPARE];
const TWO_VERSIONS: Settings = &[PAIR, VERSION];
const THIRD_IN_ANY_ROLE: Settings = &[LATER, ANY_ROLE];

#[rustfmt::skip]
const SEARCHES: [(&str, &str, Settings, &[forms::Mutation]); 32] = [
    ("safety", "safety", &[], &[]),
    ("block-safety", "safety", &[BLOCK], &[]),
    ("hit-safety", "safety", UNDER_A_HIT, &[]),
    ("two-fills-safety", "safety", TWO, &[]),
    ("later-version-safety", "safety", AGAIN, &[]),
    ("omitted-version-safety", "safety", &[VERSION, BOTH], &[]),
    ("omitted-version-third-tenure-safety", "safety", &[LATER, VERSION, BOTH], &[]),
    ("three-owners-safety", "safety", &[THREE], &[]),
    ("three-owners-one-omitted-safety", "safety", &[THREE, LEFT_OUT], &[]),
    ("third-tenure-safety", "safety", THIRD, &[]),
    ("names-alone", HIT, UNDER_A_HIT, EVERY_WAIT_OFF),
    ("broad-two-fills-hit-safety", "safety", &[PAIR, READ], &[]),
    ("broad-block-third-tenure-safety", "safety", &[LATER, BLOCK, READ], &[]),
    ("broad-any-role-two-fills-safety", "safety", &[PAIR, ANY_ROLE], &[]),
    ("broad-any-role-third-tenure-safety", "safety", THIRD_IN_ANY_ROLE, &[]),
    ("broad-two-later-versions-safety", "safety", TWO_VERSIONS, &[]),
    ("broad-later-version-third-tenure-safety", "safety", &[LATER, VERSION], &[]),
    ("answered-first-safety", "safety", AHEAD, &[]),
    ("answered-first-hit-safety", "safety", AHEAD_UNDER_A_HIT, &[]),
    ("answered-first-later-version-safety", "safety", AHEAD_AGAIN, &[]),
    ("answered-first-two-fills-safety", "safety", AHEAD_TWO, &[]),
    ("answered-first-three-versions-safety", "safety", THREE_VERSIONS, &[]),
    ("answered-first-versions-under-a-hit-safety", "safety", VERSIONS_UNDER_A_HIT, &[]),
    ("broad-answered-first-three-versions-on-three-pages-safety", "safety", &[FIRST, LONE, THREE_SPARE, PAIR, VERSION],
     &[]),
    ("broad-answered-first-block-third-tenure-safety", "safety", &[FIRST, LATER, BLOCK], &[]),
    ("broad-answered-first-later-version-third-tenure-safety", "safety", &[FIRST, LATER, VERSION], &[]),
    ("answered-first-move-safety", "safety", &[FIRST, MOVED, LONE, ONE_SPARE], &[]),
    ("move-doubled-record-safety", "safety", &[MOVED, DOUBLED, LONE, ONE_SPARE], &[]),
    ("move-hit-safety", "safety", &[MOVED, READ, LONE, ONE_SPARE], &[]),
    ("move-there-and-back-safety", "safety", &[("MOVES", "2"), LONE, ONE_SPARE], &[]),
    ("move-doubled-record-third-tenure-safety", "safety", &[MOVED, DOUBLED, LATER, LONE, NO_FILL], &[]),
    ("broad-move-two-owners-safety", "safety", MOVES, &[]),
];

const REPUBLISHED: &[&str] = &["askPublish(Set())", "answer"];
const CERTIFIED: &[&str] = &["flush", "askEnd", "answer"];
const FIRST_LEFT: &[&str] = &["evict(1)"];
const SECOND_LEFT: &[&str] = &["evict(2)"];
const FIRST_BACK: &[&str] = &["reuse(1)"];
const SECOND_BACK: &[&str] = &["reuse(2)"];
const FILL: &[&str] = &["begin(3, 2, 1)"];
const FILL_TOO: &[&str] = &["begin(4, 3, 1)"];
const FIRST_WRITTEN: &[&str] = &["endFirst(3, true)"];
const PAGE_WRITTEN: &[&str] = &["send(1, false)", "endTail(1, true)"];
const PAGE_FAILED: &[&str] = &["send(1, false)", "endTail(1, false)"];
const PUBLISHED: &[&str] = &["publish(3)"];
const PENDING: &[&str] = &[
    "evict(1)",
    "askPublish(Set())",
    "answer",
    "reuse(1)",
    "begin(3, 2, 1)",
    "endFirst(3, true)",
    "acknowledge(3)",
];
const VERSION_PENDING: &[&str] = &[
    "evict(2)",
    "askPublish(Set())",
    "answer",
    "reuse(2)",
    "begin(3, 3, 1)",
    "endFirst(3, true)",
    "acknowledge(3)",
];
const RECORDED: &[&str] = &["insert(3)"];
const DEAD_ROW_WRITTEN: &[&str] = &["send(1, true)", "endTail(1, true)"];
/// A hit asks for the first version, and a REPLACE by the second one is certified under it.
const REPLACED_UNDER_A_HIT: &[&str] = &[
    "ask(1)",
    "begin(2, 3, 1)",
    "endFirst(2, true)",
    "send(1, false)",
    "endTail(1, true)",
    "publish(2)",
    "flush",
    "askEnd",
    "answer",
];
const CUT_AHEAD_OF_THE_REMOVE: &[&str] = &[
    "crash",
    "cease(1, false)",
    "recover(Set(), 1, 0, Set(), Set())",
];
const CUT_BEHIND_THE_REMOVE: &[&str] = &[
    "crash",
    "cease(2, false)",
    "recover(Set(), 2, 0, Set(), Set())",
];
const CUT_BEHIND_THREE_BLOCKS: &[&str] = &[
    "crash",
    "cease(3, false)",
    "recover(Set(), 3, 0, Set(), Set())",
];
const SECOND_VERSION_PENDING: &[&str] = &["begin(2, 3, 1)", "endFirst(2, true)", "acknowledge(2)"];
const ROW_MOVED: &[&str] = &[
    "copy(1, 1)",
    "send(1, false)",
    "endTail(1, true)",
    "queueMove(1, NONE)",
];
const BOTH_ROWS_MOVED: &[&str] = &[
    "copy(1, 1)",
    "copy(2, 1)",
    "send(1, false)",
    "endTail(1, true)",
    "queueMove(1, NONE)",
    "queueMove(2, NONE)",
    "flush",
    "flush",
];
const STOPPED: &[&str] = &["crash", "cease(0, false)"];
const WHOLE: &[&str] = &["recover(Set(), 0, 0, Set(), Set())"];
const LOST: &[&str] = &["recover(Set(), 0, 0, Set(0), Set())"];
const OMITTED: &[&str] = &["recover(Set(), 0, 0, Set(), Set(1))"];
const HOLED: &[&str] = &["recover(Set(2), 0, 0, Set(), Set())"];
const OPENED: &[&str] = &["openLog", "answer"];
const FLUSHED: &[&str] = &["flush"];
const REPLACED: &[&str] = &[
    "evict(2)",
    "askPublish(Set())",
    "answer",
    "reuse(2)",
    "begin(3, 3, 1)",
    "endFirst(3, true)",
    "send(1, false)",
    "endTail(1, true)",
    "publish(3)",
];
const REPLACE_MISREAD: &[&str] = &[
    "crash",
    "cease(1, false)",
    "recover(Set(), 1, 0, Set(), Set())",
];
const REPLACED_ON_ONE_PAGE: &[&str] = &[
    "evict(1)",
    "evict(2)",
    "askPublish(Set())",
    "answer",
    "reuse(1)",
    "reuse(2)",
    "begin(3, 2, 1)",
    "begin(4, 3, 1)",
    "endFirst(3, true)",
    "endFirst(4, true)",
    "send(1, false)",
    "endTail(1, true)",
    "publish(3)",
    "publish(4)",
    "flush",
    "flush",
    "flush",
    "flush",
    "askEnd",
    "answer",
    "reuse(3)",
];
/// A version with no row replaces the first object, and a cut follows behind its flushed REPLACE.
const ROWLESS_REPLACED: &[&str] = &[
    "begin(3, 4, NONE)",
    "endFirst(3, true)",
    "publish(3)",
    "flush",
    "crash",
    "cease(1, false)",
];
const ONE_OF_TWO_LOST: &[&str] = &[
    "evict(2)",
    "askPublish(Set())",
    "answer",
    "reuse(2)",
    "begin(3, 3, 1)",
    "endFirst(3, true)",
    "send(1, false)",
    "endTail(1, true)",
    "publish(3)",
    "crash",
    "cease(2, false)",
    "recover(Set(), 2, 0, Set(1), Set())",
];

#[rustfmt::skip]
const RUNS: [(&str, Settings, Parts, &str); 37] = [
    ("later-version-on-another-page-and-the-old-page-back", AGAIN,
     &[REPLACED, FLUSHED, CERTIFIED, FIRST_BACK],
     "st.index == Set(3) and own(3) and st.pool == Set(0, 2) and st.count.get(1) == 1"),
    ("later-version-on-the-page-of-the-one-it-replaces", TWO_VERSIONS, &[REPLACED_ON_ONE_PAGE],
     "st.index == Set(4) and own(4) and page(1).rows == Set(3, 4) and st.count.get(1) == 1 and st.pool == Set(0, 2)"),
    ("later-version-with-no-row", AGAIN,
     &[SECOND_LEFT, REPUBLISHED, SECOND_BACK, &["begin(3, 3, NONE)"], FIRST_WRITTEN, PUBLISHED, FLUSHED, CERTIFIED,
       FIRST_BACK],
     "st.index == Set(3) and own(3) and st.pool == Set(0, 1, 2)"),
    ("misread-REPLACE-brings-the-earlier-version-back", AGAIN, &[REPLACED, REPLACE_MISREAD],
     "st.index == Set(1) and own(1)"),
    ("covered-version-stays-out-behind-a-misread-REPLACE", AGAIN,
     &[REPLACED, &["evict(3)", "cover"], REPLACE_MISREAD],
     "st.index == Set() and st.omitted == Set(1) and st.mark == 3"),
    ("fill-takes-a-page-ahead-of-the-pass-s-last-unit", &[LATER, BOTH],
     &[&["crash", "cease(1, false)", "recover(Set(), 1, 0, Set(), Set(2))"], REPUBLISHED, FIRST_BACK,
       &["sweep(0)", "begin(3, 2, 0)", "sweep(1)"]],
     "tailAt(0).rows == Set(3) and st.count.get(0) == 1 and st.bits == Set() and st.pool == Set(1)"),
    ("one-owner-leaves-one-is-omitted-and-one-stays", &[LATER, THREE],
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, &["sweep(0)"]],
     "st.index == Set(3) and own(3) and st.count.get(0) == 1 and st.bits == Set() and st.pool == Set(1, 2, 3)"),
    ("one-owner-left-and-the-other-is-hit", UNDER_A_HIT,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN, &["ask(2)"]],
     "st.hits == Set({object: 2, tail: 0}) and served(2) and own(2) and page(2).first == 3 and page(0).rows == LAID"),
    ("page-back-behind-both-owners", &[],
     &[FIRST_LEFT, SECOND_LEFT, &["flush"], CERTIFIED, FIRST_BACK, SECOND_BACK,
       &["begin(3, 2, 0)", "send(0, false)", "endTail(0, true)", "endFirst(3, true)"], PUBLISHED],
     "st.index == Set(3) and own(3) and page(0).rows == Set(3)"),
    ("start-loses-one-page-and-serves-the-other", &[], &[ONE_OF_TWO_LOST],
     "st.index == Set(1) and own(1) and st.lost == Set(3)"),
    ("start-loses-the-tail-page-and-installs-the-version-with-no-row", ROWLESS,
     &[ROWLESS_REPLACED, &["recover(Set(), 1, 0, Set(0), Set())"]],
     "st.index == Set(3) and own(3) and object(3).place.tail == NONE and st.lost == Set(2)"),
    ("lost-page-read-whole-at-the-next-start", THIRD, &[STOPPED, LOST, STOPPED, WHOLE],
     "st.index == LAID and own(1) and own(2) and st.lost == Set()"),
    ("lost-page-used-again-behind-its-owners-removals", THIRD,
     &[STOPPED, LOST, OPENED, FIRST_LEFT, SECOND_LEFT, &["flush"], CERTIFIED, FIRST_BACK, SECOND_BACK,
       &["begin(3, 2, 0)"]],
     "object(3).stage == \"open\" and tailAt(0).rows == Set(3) and nameables == Set()"),
    ("omitted-owner-s-page-used-again-behind-the-Publish", THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, &["begin(3, 2, 0)"]],
     "object(3).stage == \"open\" and tailAt(0).rows == Set(3) and nameables == Set()"),
    ("page-under-a-damaged-checkpoint-unit-used-again-behind-the-Publish", THIRD,
     &[STOPPED, HOLED, OPENED, FIRST_LEFT, REPUBLISHED, FIRST_BACK, &["begin(3, 2, 0)"]],
     "object(3).stage == \"open\" and tailAt(0).rows == Set(3) and nameables == Set()"),
    ("first-page-used-again-beside-the-open-tail-page", TWO,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN, &["end(3)", "giveBack(3)", "begin(4, 2, 1)"],
       &["send(1, true)", "endFirst(4, true)", "endTail(1, true)", "publish(4)"]],
     "st.index == Set(2, 4) and own(2) and own(4) and page(1).rows == Set(3, 4)"),
    ("open-tail-page-never-leaves", &[],
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN,
       &["crash", "cease(1, false)", "recover(Set(), 1, 0, Set(), Set())"]],
     "st.index == Set(2) and own(2) and page(1) == TORN and page(2).first == 3"),
    ("one-first-page-fails-and-the-other-owner-is-published", TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, FILL_TOO,
       &["endFirst(3, false)", "endFirst(4, true)"], PAGE_WRITTEN, &["publish(4)"]],
     "st.index == Set(4) and own(4) and st.failed == Set(2)"),
    ("failed-page-lands-in-part-and-the-next-tenure-uses-it", &[LATER, PAIR],
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, PAGE_FAILED,
       &["land({unit: 1, page: tailPage(Set(3))}, false)", "crash", "cease(1, false)", "recover(Set(), 1, 0, Set(), Set())"],
       OPENED, &["begin(4, 2, 1)"]],
     "st.index == Set(2) and own(2) and page(1) == TORN and tailAt(1).rows == Set(4)"),
    ("lone-fill-answered-ahead-of-its-page-and-recorded-behind-it", AHEAD, &[PENDING, PAGE_WRITTEN, RECORDED],
     "st.index == Set(2, 3) and own(3) and page(1).rows == Set(3) and insertEnd(3) == 2 and st.count.get(1) == 1"),
    ("three-versions-of-a-key-the-second-dropped-while-its-page-waits", THREE_VERSIONS,
     &[SECOND_VERSION_PENDING, CERTIFIED, FIRST_BACK,
       &["begin(3, 2, 0)", "endFirst(3, true)", "acknowledge(3)", "send(0, false)", "endTail(0, true)"], RECORDED,
       &["send(1, true)", "endTail(1, true)", "giveBack(2)"]],
     "st.index == Set(3) and own(3) and st.pool == Set(1, 3) and insertEnd(2) == 0 and insertEnd(3) == 2 and logEnd == 2"),
    ("replaced-version-s-units-used-again-while-the-new-page-waits", THREE_VERSIONS,
     &[SECOND_VERSION_PENDING, CERTIFIED, FIRST_BACK, &["begin(3, 2, 0)"]],
     "object(2).stage == \"answered\" and tailAt(1).step == \"open\" and object(3).place == {first: 2, tail: 0}"),
    ("replaced-version-s-units-used-again-behind-the-hit-s-answer", VERSIONS_UNDER_A_HIT,
     &[REPLACED_UNDER_A_HIT, &["all { st.holders.contains(1), removalEnd(1) <= certain, answered(1) }"], FIRST_BACK,
       &["begin(3, 2, 0)"]],
     "st.index == Set(2) and own(2) and object(3).place == {first: 2, tail: 0}"),
    ("older-version-back-where-the-cut-took-the-REMOVE", AHEAD_AGAIN, &[VERSION_PENDING, CUT_AHEAD_OF_THE_REMOVE],
     "st.index == Set(1) and own(1)"),
    ("older-version-out-behind-a-cut-between-REMOVE-and-INSERT", AHEAD_AGAIN, &[VERSION_PENDING, CUT_BEHIND_THE_REMOVE],
     "st.index == Set() and st.replaced == Set(1) and insertEnd(3) == 0"),
    ("INVALIDATE-between-the-answer-and-the-INSERT", AHEAD_AGAIN,
     &[VERSION_PENDING, &["evict(3)", "cover"], DEAD_ROW_WRITTEN, CUT_AHEAD_OF_THE_REMOVE],
     "st.index == Set() and st.omitted == Set(1) and st.mark == 3 and page(1).rows == Set(3)"),
    ("checkpoint-leaves-a-pending-fill-out-and-its-INSERT-follows", AHEAD,
     &[PENDING, SECOND_LEFT, REPUBLISHED, PAGE_WRITTEN, RECORDED, CUT_BEHIND_THREE_BLOCKS],
     "st.index == Set(3) and own(3) and st.record.rows == Set() and st.record.cut == 2"),
    ("failed-page-turns-its-answered-fill-into-a-miss", AHEAD, &[PENDING, PAGE_FAILED],
     "st.index == Set(2) and own(2) and st.doomed == Set(3) and st.failed == Set(1, 2) and insertEnd(3) == 0"),
    ("page-held-to-its-end-with-every-fill-gone", AHEAD,
     &[PENDING, &["evict(3)", "giveBack(3)", "send(1, true)"]],
     "tailAt(1).sent == Set(3) and taken(3) and st.pool == Set(2) and logEnd == 1"),
    ("fill-that-left-behind-its-INSERT-gets-a-REMOVE", AHEAD,
     &[PENDING, PAGE_WRITTEN, RECORDED, &["evict(3)"], CUT_BEHIND_THREE_BLOCKS],
     "st.index == Set(2) and own(2) and insertEnd(3) == 2 and blockAt(2).remove == 3"),
    ("planned-stop-keeps-each-answered-fill", AHEAD,
     &[PENDING, PAGE_WRITTEN, RECORDED, &["flush", "flush", "close", "recover(Set(), 2, 0, Set(), Set())"]],
     "st.index == Set(2, 3) and own(2) and own(3)"),
    ("hit-from-memory-outlives-the-page-of-a-fill-that-left", AHEAD_UNDER_A_HIT,
     &[PENDING, &["ask(3)", "evict(3)"], DEAD_ROW_WRITTEN],
     "st.hits == Set({object: 3, tail: 1}) and own(3) and st.pool == Set(1) and object(3).stage == \"dropped\""),
    ("moving-record-lost-at-the-tail", MOVES, &[ROW_MOVED, &["crash", "cease(1, false)"], WHOLE],
     "st.index == LAID and own(1) and object(1).place.tail == 0 and page(1).rows == Set(1) and logEnd == 1"),
    ("moving-record-under-a-REMOVE", MOVES_TWICE,
     &[ROW_MOVED, &["evict(1)", "repeatMove(1)"], CUT_BEHIND_THREE_BLOCKS],
     "st.index == Set(2) and own(2) and blockAt(1).remove == 1 and blockAt(2).move == blockAt(0).move"),
    ("moving-record-doubled", MOVES_TWICE, &[ROW_MOVED, &["repeatMove(1)"], CUT_BEHIND_THE_REMOVE],
     "st.index == LAID and own(1) and object(1).place.tail == 1 and blockAt(0).move == blockAt(1).move"),
    ("old-page-back-behind-its-last-moved-owner", MOVES,
     &[BOTH_ROWS_MOVED, &["askEnd", "answer", "release(1)", "release(2)"]],
     "st.index == LAID and own(1) and own(2) and st.pool == Set(0) and st.count.get(1) == 2"),
    ("failed-new-page-leaves-its-owner-at-the-old-one", MOVES,
     &[&["copy(1, 1)", "send(1, false)", "endTail(1, false)"]],
     "st.index == LAID and own(1) and object(1).place.tail == 0 and st.failed == Set(1)"),
];

const UNNAMED: &str = "HandedOutIsUnnamed";
const HIT: &str = "HitServesItsOwnBytes";
const WRITTEN: &str = "ListedIsWritten";
const KEPT: &str = "FailedPageIsKept";
const ONCE: &str = "TailIsWrittenOnce";
const EXACT: &str = "LostPageLosesItsOwnersAlone";
const OTHERS: &str = "OtherOwnersStand";
const FREE: &str = "PoolIsFree";
const ENDED: &str = "EndedFillIsUnlisted";

const AT_ITS_FLUSH: forms::Mutation = (CERTAIN, "val certified = end > 0 and end <= st.flushed");
const HANDS_OUT: &str = "def handsOut: bool = opened and not(st.holed)";
const CERTAIN: &str = "val certified = end > 0 and end <= certain";
const UNREAD: forms::Mutation = (
    "def unread(o: int): bool = not(reading(o))",
    "def unread(o: int): bool = true",
);
const EVERY_WAIT_OFF: &[forms::Mutation] = &[
    (HANDS_OUT, "def handsOut: bool = true"),
    (CERTAIN, "val certified = true"),
    UNREAD,
    NOT_SPARED,
    (BEHIND, "val behind = true"),
];
const NOT_SPARED: forms::Mutation = (
    "val spared = s.bits.contains(t) and not(republished(s))",
    "val spared = false",
);
const BEHIND: &str = "val behind = republished(st)";
const BITS: &str = "val bits = omitted.map(o => s.objects.get(o).place.tail).exclude(Set(NONE))";
const COUNTED: &str =
    "val counted = if (t == NONE) rest.count else rest.count.setBy(t, n => n + 1)";
const FOUND: &str = "val held = found";
const RELEASED: &str = "val behind = object(o).since <= certain";
const FINDS: &str = "bool = at == m.from";
const HELD: &str = "val held = Set(t).union(owners.map(o => object(o).place.first))";

#[rustfmt::skip]
const CONTROLS: [Control; 50] = [
    ("replaced-owner-s-units-back-at-the-append", UNNAMED, TWO_VERSIONS,
     &[REPLACED, &["begin(4, 2, 0)"]],
     &[("st' = settled(noted(listed, \"dead\"",
        "st' = settled(noted(old.fold(listed, (s, v) => leave(s, v)), \"dead\"")]),
    ("later-version-counted-on-the-earlier-one-s-page", UNNAMED, TWO_VERSIONS,
     &[REPLACED, FLUSHED, CERTIFIED, FIRST_BACK, &["begin(4, 2, 1)"]],
     &[(COUNTED, "val counted = if (t == NONE) rest.count \
        else rest.count.setBy(old.fold(t, (_, v) => object(v).place.tail), n => n + 1)")]),
    ("two-versions-on-one-page-counted-once", FREE, TWO_VERSIONS, &[REPLACED_ON_ONE_PAGE],
     &[(COUNTED, "val counted = if (t == NONE or old.exists(v => object(v).place.tail == t)) rest.count \
        else rest.count.setBy(t, n => n + 1)")]),
    ("version-that-a-later-one-supersedes-not-held", UNNAMED, &[BOTH], &[&["begin(3, 2, 0)"]],
     &[(FOUND, "val held = found.filter(o => not(found.exists(v => supersedes(v, o))))")]),
    ("INVALIDATE-covers-the-installed-version-alone", "CoveredIsNotServed", AGAIN,
     &[REPLACED, &["evict(3)", "cover"], REPLACE_MISREAD],
     &[("val barred = found.filter(o => covered(o))", "val barred = found.filter(o => o == st.mark)")]),
    ("bit-cleared-at-the-Publish-s-submit", UNNAMED, THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, CERTIFIED, &["askPublish(Set())"], SECOND_BACK, &["begin(3, 3, 0)"]],
     &[("st' = {...st, asked: r}", "st' = {...st, asked: r, bits: if (r.by == now) Set() else st.bits}")]),
    ("pass-ahead-of-the-Publish-s-answer", UNNAMED, THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, CERTIFIED, SECOND_BACK,
       &["askPublish(Set())", "sweep(0)", "begin(3, 3, 0)"]],
     &[(BEHIND, "val behind = records.exists(r => r.by == now)")]),
    ("pass-behind-a-Publish-that-keeps-an-earlier-suffix", UNNAMED, &[LATER, BLOCK],
     &[&["crash", "cease(2, false)", "recover(Set(), 1, 0, Set(), Set(1))", "askPublish(Set(1))", "answer", "sweep(0)",
         "begin(3, 3, 0)"]],
     &[("s.record.by == s.tenure and s.record.cut >= s.starts.get(s.tenure)", "s.record.by == s.tenure")]),
    ("bit-left-out-beside-an-installed-owner", UNNAMED, THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, CERTIFIED, SECOND_BACK, &["begin(3, 3, 0)"]],
     &[(BITS, "val bits = omitted.map(o => s.objects.get(o).place.tail).filter(u => count.get(u) == 0)")]),
    ("bit-on-every-unit-behind-a-damaged-checkpoint-unit", FREE, THIRD_IN_ANY_ROLE,
     &[STOPPED, HOLED, REPUBLISHED, &["sweep(2)"]],
     &[(BITS, "val bits = if (s.holed) tailUnits \
        else omitted.map(o => s.objects.get(o).place.tail).exclude(Set(NONE))")]),
    ("bit-stays-on-a-page-that-came-back", FREE, THIRD_IN_ANY_ROLE,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK,
       &["begin(3, 0, 1)", "sweep(0)"]],
     &[("bits: s.bits.exclude(Set(u))}, \"twice\"", "bits: s.bits}, \"twice\"")]),
    ("unit-freed-at-the-first-member-s-removal", UNNAMED, &[],
     &[FIRST_LEFT, CERTIFIED, FIRST_BACK, &["begin(3, 2, 0)"]],
     &[("if (left == 0 and not(spared))", "if (not(spared))")]),
    ("unit-freed-at-the-last-removal-s-flush", UNNAMED, &[],
     &[FIRST_LEFT, CERTIFIED, FIRST_BACK, SECOND_LEFT, &["flush"], SECOND_BACK, &["begin(3, 2, 0)"]],
     &[AT_ITS_FLUSH]),
    ("page-count-from-the-installed-owners-alone", UNNAMED, THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, CERTIFIED, SECOND_BACK, &["begin(3, 3, 0)"]],
     &[(BITS, "val bits = Set()")]),
    ("last-owner-s-wait-taken-for-every-owner", UNNAMED, THIRD,
     &[STOPPED, OMITTED, OPENED, SECOND_LEFT, CERTIFIED, SECOND_BACK, &["begin(3, 3, 0)"]], &[NOT_SPARED]),
    ("owner-of-a-misread-INSERT-forgotten", UNNAMED, &[LATER, BLOCK],
     &[&["crash", "cease(2, false)", "recover(Set(), 1, 0, Set(), Set())", "begin(3, 3, 1)"]],
     &[(HANDS_OUT, "def handsOut: bool = not(st.holed)")]),
    ("fill-ahead-of-the-Publish-behind-a-damaged-checkpoint-unit", UNNAMED, &[LATER, VERSION],
     &[STOPPED, HOLED, OPENED, &["begin(3, 3, NONE)"]],
     &[(HANDS_OUT, "def handsOut: bool = opened")]),
    ("header-s-name-not-compared", HIT, &[],
     &[FIRST_LEFT, &["flush"], FIRST_BACK, FILL, FIRST_WRITTEN, &["crash", "cease(1, false)"], WHOLE],
     &[AT_ITS_FLUSH, ("val headed = first.first == o", "val headed = first != TORN")]),
    ("row-s-allocation-word-not-compared", HIT, &[],
     &[FIRST_LEFT, SECOND_LEFT, &["flush", "flush"], FIRST_BACK, SECOND_BACK,
       &["begin(3, 3, 0)", "send(0, false)", "endTail(0, true)", "crash", "cease(2, false)"], WHOLE],
     &[AT_ITS_FLUSH, ("val worded = rowsAt(o, t).contains(o)", "val worded = rowsAt(o, t) != Set()")]),
    ("early-publication-behind-the-first-page-alone", WRITTEN, &[],
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN, PUBLISHED],
     &[("val row = if (t == NONE) true else tailAt(t).step == \"done\"", "val row = true")]),
    ("early-publication-behind-the-tail-page-alone", WRITTEN, &[],
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, PAGE_WRITTEN, PUBLISHED],
     &[("val first = object(o).write == \"done\"", "val first = true")]),
    ("ended-fill-published", ENDED, TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, FILL_TOO, FIRST_WRITTEN, PAGE_WRITTEN,
       &["end(3)"], PUBLISHED],
     &[("val stands = object(o).stage == \"open\"", "val stands = object(o).stage != \"none\"")]),
    ("failed-tail-page-given-back", KEPT, TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, PAGE_FAILED, FILL_TOO],
     &[(HELD, "val held = owners.map(o => object(o).place.first)")]),
    ("failed-tail-page-s-first-pages-given-back", KEPT, TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, FIRST_WRITTEN, PAGE_FAILED,
       &["giveBack(3)", "begin(4, 2, 0)"]],
     &[(HELD, "val held = Set(t)")]),
    ("ended-fill-s-first-page-back-ahead-of-its-terminal", "UnitWaitsForItsWrites", TWO,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, &["end(3)", "giveBack(3)", "begin(4, 2, 1)"]],
     &[("val quiet = object(o).write != \"sent\"", "val quiet = true")]),
    ("row-added-behind-the-seal", ONCE, TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, &["send(1, false)"], FILL_TOO],
     &[("val joins = page.step == \"open\"", "val joins = Set(\"open\", \"sent\").contains(page.step)")]),
    ("tail-page-written-again-for-an-owner-that-left", ONCE, &[], &[FIRST_LEFT],
     &[("noted({...out(st, o), index: index, log:",
        "noted({...withTail(st, object(o).place.tail, {step: \"sent\", rows: index, sent: index, sends: 2}), \
         index: index, log:")]),
    ("lost-page-s-first-pages-handed-out", "LostPageIsHeld", THIRD, &[STOPPED, LOST, OPENED, FILL],
     &[(FOUND, "val held = index")]),
    ("lost-page-takes-another-page-s-owners", EXACT, &[], &[ONE_OF_TWO_LOST],
     &[("val lost = listed.filter(o => unread.contains(places.get(o).tail))",
        "val lost = listed.filter(_ => unread != Set())")]),
    ("object-with-no-row-lost-to-a-failed-read", EXACT, ROWLESS,
     &[ROWLESS_REPLACED, &["recover(Set(), 1, 0, Set(NONE), Set())"]],
     &[("val onUnits = unread.subseteq(UNITS)", "val onUnits = true")]),
    ("lost-page-s-owners-stay-listed", EXACT, &[], &[STOPPED, LOST],
     &[("val index = listed.exclude(lost).exclude(omitted)", "val index = listed.exclude(omitted)")]),
    ("removal-takes-the-page-s-other-owners", OTHERS, &[], &[FIRST_LEFT],
     &[("val gone = Set(o)", "val gone = tailAt(object(o).place.tail).rows")]),
    ("units-back-under-an-open-hit", OTHERS, UNDER_A_HIT,
     &[&["ask(1)"], FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, FIRST_WRITTEN], &[UNREAD]),
    ("replaced-version-s-units-back-under-an-open-hit", OTHERS, VERSIONS_UNDER_A_HIT,
     &[REPLACED_UNDER_A_HIT, FIRST_BACK, &["begin(3, 2, 0)"], FIRST_WRITTEN],
     &[("certified or unlisted, unread(o), st' = leave(st, o)",
        "certified or unlisted, unread(o) or st.replaced.contains(o), st' = leave(st, o)")]),
    ("answer-ahead-of-the-first-page", WRITTEN, AHEAD,
     &[FIRST_LEFT, REPUBLISHED, FIRST_BACK, FILL, &["acknowledge(3)"]],
     &[("val written = object(o).write == \"done\"", "val written = true")]),
    ("INSERT-ahead-of-the-tail-page-s-end", WRITTEN, AHEAD, &[PENDING, RECORDED],
     &[("val landed = st.due.contains(o)", "val landed = true")]),
    ("REMOVE-behind-the-tail-page-s-end", "ReplacedVersionStaysOut", AHEAD_AGAIN,
     &[VERSION_PENDING, CUT_AHEAD_OF_THE_REMOVE],
     &[("val queued = if (removal == NO_BLOCK) st.log else appended(removal)", "val queued = st.log"),
       ("val block = {...NO_BLOCK, insert: o, at: t}",
        "val block = {...NO_BLOCK, insert: o, at: t, \
         remove: st.replaced.filter(v => removalEnd(v) == 0).fold(NONE, (a, b) => larger(a, b))}")]),
    ("dropped-INSERT-that-still-comes", ENDED, AHEAD, &[PENDING, &["evict(3)"], DEAD_ROW_WRITTEN, RECORDED],
     &[("val owed = st.holders.filter(o => WAITING.contains(object(o).stage)",
        "val owed = st.holders.filter(o => WAITING.union(Set(\"dropped\")).contains(object(o).stage)")]),
    ("checkpoint-lists-a-pending-fill", WRITTEN, AHEAD, &[PENDING, &["askPublish(Set())"]],
     &[("val rows = installed.filter(o => object(o).stage != \"answered\")", "val rows = installed")]),
    ("slot-used-again-ahead-of-the-tail-page-s-end", WRITTEN, AHEAD_TWO,
     &[FIRST_LEFT, SECOND_LEFT, REPUBLISHED, FIRST_BACK, SECOND_BACK, FILL, FIRST_WRITTEN,
       &["acknowledge(3)", "evict(3)", "giveBack(3)", "send(1, true)", "begin(4, 3, 0)", "endFirst(4, true)",
         "acknowledge(4)", "endTail(1, true)", "insert(4)"]],
     &[("(st.holders.contains(o) or named(o))", "st.holders.contains(o)")]),
    ("replaced-version-s-units-back-ahead-of-the-certified-end", UNNAMED, THREE_VERSIONS,
     &[SECOND_VERSION_PENDING, FLUSHED, FIRST_BACK, &["begin(3, 2, 0)"]], &[AT_ITS_FLUSH]),
    ("failed-page-s-answered-fills-stay-visible", KEPT, AHEAD, &[PENDING, PAGE_FAILED],
     &[("index: installed.exclude(owners),", "index: installed,")]),
    ("planned-stop-with-a-page-open", "PlannedStopRecordsEach", AHEAD, &[PENDING, FLUSHED, &["close"]],
     &[("val ended = UNITS.forall(t => not(Set(\"open\", \"sent\").contains(tailAt(t).step)))", "val ended = true"),
       ("val noneWaits = OBJECTS.forall(o => not(WAITING.contains(object(o).stage)))", "val noneWaits = true")]),
    ("moved-row-s-old-page-back-at-the-durable-end", UNNAMED, &[MOVED, ONE_SPARE],
     &[BOTH_ROWS_MOVED, &["release(1)", "release(2)", "begin(3, 4, 0)"]],
     &[(RELEASED, "val behind = object(o).since <= st.flushed")]),
    ("moved-row-s-old-page-back-behind-an-equal-earlier-record", UNNAMED, &[MOVED, LATER, LONE, ONE_SPARE],
     &[ROW_MOVED, &["crash", "cease(1, false)"], WHOLE, &["askPublish(Set(1))", "answer"], ROW_MOVED,
       &["release(1)", "begin(2, 3, 0)"]],
     &[(RELEASED, "val behind = logged.filter(i => blockAt(i).move == moveOf(o)) \
        .fold(logEnd, (a, b) => if (a < b) a else b) < certain")]),
    ("moving-record-installs-its-object", OTHERS, MOVES_TWICE,
     &[ROW_MOVED, FIRST_LEFT, &["askPublish(Set())", "repeatMove(1)", "answer"], FIRST_BACK, FILL, FIRST_WRITTEN,
       CUT_BEHIND_THREE_BLOCKS],
     &[(FINDS, "bool = Set(NONE, m.from).contains(at)"),
       (".union(blocks.map(i => blockAt(i).insert))",
        ".union(blocks.map(i => blockAt(i).insert)).union(blocks.map(i => blockAt(i).move.object))")]),
    ("skipped-moving-record-drops-the-rest-of-its-block", OTHERS, MOVES,
     &[&["copy(1, 1)"], PAGE_WRITTEN, &["queueMove(1, 2)"], CERTIFIED, &["release(1)", "reuse(2)", "begin(3, 3, 0)"],
       FIRST_WRITTEN, &["crash", "cease(1, false)", "recover(Set(1), 1, 0, Set(), Set())"]],
     &[("val removed = blocks.map(i => blockAt(i).remove)",
        "val removed = blocks.filter(i => blockAt(i).move == NO_MOVE or finds(blockAt(i).move, placed(current, \
         blockAt(i).move.object, damaged, OWNERS.mapBy(s => if (ends.get(s) < i) ends.get(s) else i)))) \
         .map(i => blockAt(i).remove)")]),
    ("moving-record-ahead-of-the-new-page-s-end", OTHERS, MOVES, &[&["copy(1, 1)", "queueMove(1, NONE)"]],
     &[("val copied = tailAt(t).step == \"done\"", "val copied = true")]),
    ("old-page-back-under-a-hit-that-read-it", OTHERS, &[MOVED, READ],
     &[&["ask(1)"], SECOND_LEFT, ROW_MOVED, FLUSHED, CERTIFIED,
       &["release(1)", "reuse(2)", "begin(3, 3, 0)", "send(0, false)", "endTail(0, true)"]],
     &[("val quiet = st.hits.forall(h => h.object != o or h.tail != old)", "val quiet = true")]),
    ("load-counts-a-moved-object-at-its-old-page", FREE, MOVES, &[ROW_MOVED, CUT_AHEAD_OF_THE_REMOVE],
     &[("counted.filter(o => s.objects.get(o).place.tail == u)",
        "counted.filter(o => (if (s.record.rows.contains(o)) s.record.tails.get(o) else s.objects.get(o).place.tail) == u)")]),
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

fn owned(mutations: &[forms::Mutation]) -> Vec<(String, String)> {
    let pair = |&(old, new): &forms::Mutation| (old.to_owned(), new.to_owned());
    mutations.iter().map(pair).collect()
}

fn progress(name: &str) -> CaseFields {
    CaseFields {
        temporal: Some("progress".into()),
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
    }
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?];
    for (name, invariant, settings, mutations) in SEARCHES {
        let search = Case::try_from(CaseFields {
            invariant: Some(invariant.into()),
            mutations: owned(mutations),
            ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
        })?;
        cases.push(forms::settled(search, settings)?);
    }
    for (name, settings) in [("progress", PLAIN), ("answered-first-progress", AHEAD)] {
        cases.push(forms::settled(Case::try_from(progress(name))?, settings)?);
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
        cases.push(Case::try_from(CaseFields {
            mutations: owned(mutations),
            ..stepped(name, invariant, settings, parts)?
        })?);
    }
    let starved = Case::try_from(CaseFields {
        expected: Expected::Violation,
        mutations: owned(&[(
            "val leaves = tailAt(t).step == \"open\"",
            "val leaves = tailAt(t).step == \"open\" and fillsOf(st, t).size() > 1",
        )]),
        ..progress("control-page-waits-for-a-second-fill")
    })?;
    cases.push(forms::settled(starved, AHEAD)?);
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
    argv: |case, quint, directory, port, _| match case.fields().temporal() {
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
