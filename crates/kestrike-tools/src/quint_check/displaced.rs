//! `quint/displaced.qnt` models a takeover and a restart over a journal region that has turned, with an earlier
//! tenure's write still open.

use super::dispatch::Module;
use super::traces::{Declaration, Trace};
use super::{Case, CaseFields, Command, Expected, Family, Refusal, Settings, Traces, forms};
use crate::fixtures;
use crate::fixtures::case::{grouped, module};
use crate::json::{Integer, Object, Value};

#[cfg(test)]
#[path = "displaced_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "displaced";
const FIXTURES: &str = "crates/kestrike/src/storage/displaced_replay_fixtures";
const REPLAY_TEST: &str = "storage::displaced_replay_tests::generated_displaced_traces_replay";
type Pairs = &'static [(&'static str, &'static str)];
type Recipe = &'static [&'static [&'static str]];

const CONSTANTS: Pairs = &[
    ("END_SELF", "false"),
    ("END_FOREIGN", "true"),
    ("DETACH", "true"),
    ("DISABLE", "true"),
    ("STAYS_LANDED", "true"),
    ("ROADS", r#"Set("restart", "takeover", "attached")"#),
    ("TENURES", "2"),
    ("BLOCKS", "1"),
    ("FILLS", "1"),
    ("STAGES", "1"),
    ("INVALIDATES", "0"),
    ("BAD_ENDS", "0"),
    ("HIDDEN", "0"),
    ("QUEUE", "1"),
    ("RETRIES", "0"),
    ("SPLIT", "false"),
    ("HOLDS_GRANTED", "true"),
    ("EARLY_CUTS", "false"),
    ("COUNTED", "false"),
];
const RECIPE_BOUNDS: Pairs = &[
    ("TENURES", "9"),
    ("BLOCKS", "9"),
    ("FILLS", "9"),
    ("STAGES", "9"),
    ("INVALIDATES", "9"),
    ("BAD_ENDS", "9"),
    ("HIDDEN", "9"),
    ("QUEUE", "2"),
    ("RETRIES", "2"),
    ("EARLY_CUTS", "true"),
];

#[rustfmt::skip]
const SLOT_ACROSS: Pairs = &[("TENURES", "3"), ("STAGES", "3")];
const SLOT_WITHIN: Pairs = &[("STAGES", "4"), ("HIDDEN", "1")];
#[rustfmt::skip]
const BAD_END: Pairs = &[
    ("BLOCKS", "4"), ("FILLS", "2"), ("STAGES", "3"), ("BAD_ENDS", "1"), ("QUEUE", "2"), ("RETRIES", "1"),
];
#[rustfmt::skip]
const ATTEMPTS: Pairs = &[
    ("BLOCKS", "3"), ("FILLS", "2"), ("STAGES", "2"), ("BAD_ENDS", "1"), ("HIDDEN", "1"), ("RETRIES", "1"),
];
#[rustfmt::skip]
const PAYLOAD: Pairs = &[("BLOCKS", "2"), ("FILLS", "2"), ("BAD_ENDS", "2"), ("HIDDEN", "1"), ("SPLIT", "true")];
#[rustfmt::skip]
const FOUR_BLOCKS: Pairs = &[("BLOCKS", "4"), ("FILLS", "2"), ("STAGES", "2"), ("INVALIDATES", "1"), ("HIDDEN", "1")];
#[rustfmt::skip]
const FIVE_BLOCKS: Pairs = &[
    ("TENURES", "3"), ("BLOCKS", "5"), ("FILLS", "3"), ("STAGES", "3"), ("BAD_ENDS", "1"), ("RETRIES", "1"),
    ("ROADS", r#"Set("restart")"#),
];
const LATE_RETURN: Pairs = &[("TENURES", "3"), ("FILLS", "2")];
#[rustfmt::skip]
const TWO_WRITES: Pairs = &[
    ("TENURES", "3"), ("BLOCKS", "2"), ("STAGES", "2"), ("INVALIDATES", "1"), ("BAD_ENDS", "1"), ("RETRIES", "1"),
    ("EARLY_CUTS", "true"),
];
#[rustfmt::skip]
const DAMAGED_SLOT: Pairs = &[
    ("TENURES", "3"), ("BLOCKS", "2"), ("FILLS", "2"), ("STAGES", "3"), ("ROADS", r#"Set("restart")"#),
];
const CLEARED: Pairs = &[
    ("TENURES", "5"),
    ("FILLS", "2"),
    ("STAGES", "4"),
    ("ROADS", r#"Set("restart")"#),
];
#[rustfmt::skip]
const ONE_ROAD: Pairs = &[("BLOCKS", "3"), ("STAGES", "2"), ("BAD_ENDS", "1"), ("RETRIES", "1")];

const FULL_POOL: Pairs = &[("HOLDS_GRANTED", "false")];
const LANDS_LATER: Pairs = &[("STAYS_LANDED", "false")];
const NO_DISABLE: Pairs = &[("DISABLE", "false")];
const NO_TAKEOVER_END: Pairs = &[("END_FOREIGN", "false"), ("DETACH", "false")];
const NO_END_FOREIGN: Pairs = &[("END_FOREIGN", "false")];
const NOTHING_ENDS: Pairs = &[
    ("END_FOREIGN", "false"),
    ("DETACH", "false"),
    ("DISABLE", "false"),
    ("STAYS_LANDED", "false"),
];

#[rustfmt::skip]
const SEARCHES: &[(&str, &str, &[Pairs])] = &[
    ("slot-across", "safety", &[SLOT_ACROSS]),
    ("slot-across-no-end", "checksHold", &[SLOT_ACROSS, NOTHING_ENDS]),
    ("slot-within", "safety", &[SLOT_WITHIN]),
    ("slot-within-no-end", "checksHold", &[SLOT_WITHIN, NOTHING_ENDS]),
    ("bad-end", "safety", &[BAD_END]),
    ("bad-end-no-end", "checksHold", &[BAD_END, NOTHING_ENDS]),
    ("attempts", "safety", &[ATTEMPTS]),
    ("attempts-no-end", "checksHold", &[ATTEMPTS, NOTHING_ENDS]),
    ("payload", "safety", &[PAYLOAD]),
    ("payload-no-end", "checksHold", &[PAYLOAD, FULL_POOL, NOTHING_ENDS]),
    ("four-blocks-no-end", "checksHold", &[FOUR_BLOCKS, NOTHING_ENDS]),
    ("late-return-no-end", "checksHold", &[LATE_RETURN, NOTHING_ENDS]),
    ("two-writes", "safety", &[TWO_WRITES]),
    ("two-writes-no-end", "checksHold", &[TWO_WRITES, NOTHING_ENDS]),
    ("damaged-slot-no-end", "checksHold", &[DAMAGED_SLOT, NOTHING_ENDS]),
    ("cleared-no-end", "checksHold", &[CLEARED, NOTHING_ENDS]),
    ("restart-by-disable", "safety", &[ONE_ROAD, NO_TAKEOVER_END, &[("ROADS", r#"Set("restart")"#)]]),
    ("restart-by-end-self", "safety", &[ONE_ROAD, NO_TAKEOVER_END, NO_DISABLE,
        &[("END_SELF", "true"), ("ROADS", r#"Set("restart")"#)]]),
    ("takeover-by-detach", "safety", &[ONE_ROAD, NO_END_FOREIGN, &[("ROADS", r#"Set("restart", "takeover")"#)]]),
    ("attached-by-end-foreign", "safety", &[ONE_ROAD,
        &[("DETACH", "false"), ("ROADS", r#"Set("restart", "attached")"#)]]),
];

/// `LARGER` overrides the runner's default deadline for the listed searches, in seconds.
const LARGER: &[(&str, u64)] = &[("cleared-no-end", 5400)];

const TAKEOVER: &str = r#"starts("takeover")"#;
const RESTART: &str = r#"starts("restart")"#;
const TAKEN_OVER: &[&str] = &["ends", TAKEOVER];
const RESTARTED: &[&str] = &["ends", RESTART];
const ATTACHED: &[&str] = &["ends", r#"starts("attached")"#];
const OPENED: &[&str] = &["opens"];

const POSTED: &str = r#"succeeds("payload", 1)"#;
const DURABLE: &[&str] = &[r#"succeeds("block", 1)"#];
const FILL_OUT: &[&str] = &["startFill(1, 1, 1)"];
const FILL_1: &[&str] = &["startFill(1, 1, 1)", POSTED, "insert"];
const FILL_1_KEY_2_OUT: &[&str] = &["startFill(1, 2, 1)"];
const FILL_1_KEY_2: &[&str] = &["startFill(1, 2, 1)", POSTED, "insert"];
const FILL_2: &[&str] = &["startFill(2, 2, 1)", POSTED, "insert"];
const REMOVED_1: &[&str] = &["nondet e = work.live.filter(x => x.unit == 1).oneOf() remove(e)"];
const REMOVED_2: &[&str] = &["nondet e = work.live.filter(x => x.unit == 2).oneOf() remove(e)"];
const UNSEEN: &[&str] = &[r#"hides("block", 1)"#];
const CERTIFIED: &[&str] = &["certify"];
const PASS_OUT: &[&str] = &["startPass(2, log.top)"];
const PASS_1_OUT: &[&str] = &["startPass(1, log.top)"];
const UNITS: &[&str] = &[r#"succeeds("slot", 1)"#, r#"succeeds("slot", 2)"#];
const PASS_1: &[&str] = &["startPass(1, log.top)", UNITS[0], UNITS[1], ANSWERED[0]];
const PASS_2: &[&str] = &["startPass(2, log.top)", UNITS[0], UNITS[1], ANSWERED[0]];
const ANSWERED: &[&str] = &[r#"publish("answered")"#];
const BLOCK_LANDS: &[&str] = &[r#"lands("block", 0, 1)"#];
const UNIT_LANDS: &[&str] = &[r#"lands("slot", 2, 1)"#];
const PAYLOAD_LANDS: &[&str] = &[r#"lands("payload", 1, 1)"#];
const HEADER_ERROR: &[&str] = &[r#"fails("payload", 1, "error", false)"#];
const SPLIT_FILL_1: &[&str] = &[
    "startFill(1, 1, 1)",
    POSTED,
    r#"succeeds("payload", 2)"#,
    "insert",
];
const INVALIDATED: &[&str] = &["nondet e = book.puts.oneOf() invalidate(e)"];
const BLOCK_ERROR: &[&str] = &[r#"fails("block", 1, "error", true)"#];
const BLOCK_MADE_UP: &[&str] = &[r#"fails("block", 1, "made up", true)"#];
const RESENT: &[&str] = &["resends"];
const BOUND: &[&str] = &[
    "all { not(roomFor(log.top)), disk.out == Set(), ends }",
    RESTART,
];

#[rustfmt::skip]
const RUNS: &[(&str, &[Pairs], Recipe, &str)] = &[
    ("turned", &[BAD_END],
     &[FILL_1, DURABLE, PASS_2, REMOVED_1, DURABLE, FILL_1_KEY_2, DURABLE, TAKEN_OVER],
     "owner.session == 2 and log.top == J + 1 and book.load.kept and work.live != Set()"),
    ("room-at-the-late-success", &[BAD_END],
     &[FILL_1, PASS_2, DURABLE, REMOVED_1, DURABLE, FILL_1_KEY_2, DURABLE, TAKEN_OVER],
     "owner.session == 2 and log.top == J + 1 and book.load.kept and work.live != Set()"),
    ("resend-beside-its-first-attempt", &[BAD_END],
     &[FILL_1, FILL_2, BLOCK_ERROR, RESENT, BLOCK_LANDS, DURABLE, &["sendNext"], DURABLE, RESTARTED],
     "owner.session == 2 and log.top == J and book.load.kept and work.live.size() == 2"),
    ("no-resend-behind-a-made-up-end", &[BAD_END], &[FILL_1, FILL_2, BLOCK_MADE_UP, BLOCK_LANDS, RESTARTED],
     r#"disk.medium.get(blockAt(0)).kind == "torn" and book.load.whole and work.live == Set()"#),
    ("slot-across", &[SLOT_ACROSS], &[FILL_1, DURABLE, PASS_OUT, TAKEN_OVER, PASS_2, RESTARTED],
     "store.named.n == 3 and book.load.kept and work.live != Set()"),
    ("slot-across-late-unit", &[SLOT_ACROSS, NOTHING_ENDS],
     &[FILL_1, DURABLE, PASS_OUT, TAKEN_OVER, PASS_2, UNIT_LANDS, RESTARTED],
     r#"store.named.n == 3 and owner.phase == "held""#),
    ("slot-within", &[SLOT_WITHIN], &[FILL_1, DURABLE, PASS_2, PASS_1, PASS_2, TAKEN_OVER],
     "store.named.n == 4 and book.load.kept and work.live != Set()"),
    ("slot-behind-a-bad-end", &[BAD_END],
     &[FILL_1, PASS_2, PASS_1_OUT, UNITS, BLOCK_ERROR, &["all { not(reuses(work.pass.slot)), abandonPass }"]],
     "store.named.slot == 2 and SLOTS.forall(s => not(freeSlot(s)))"),
    ("slot-behind-an-unanswered-publication", &[SLOT_WITHIN],
     &[FILL_1, DURABLE, UNANSWERED, &["all { SLOTS.forall(s => not(freeSlot(s))), ends }", TAKEOVER], OPENED, PASS_1,
       PASS_2],
     "store.named.n == 4 and book.load.whole and book.load.kept and work.live != Set()"),
    ("slot-behind-the-write-that-settles", &[BAD_END],
     &[FILL_1, DURABLE, UNANSWERED, REMOVED_1, CONFIRMED, PASS_1, DURABLE, TAKEN_OVER],
     "store.named.n == 3 and store.named.slot == 1 and book.load.whole and book.load.kept"),
    ("slot-of-a-publication-that-can-land-no-more", &[SLOT_WITHIN],
     &[FILL_1, DURABLE, STILL_OPEN, CONFIRMED, PASS_2, TAKEN_OVER],
     "store.named.n == 3 and store.named.slot == 2 and book.load.whole and book.load.kept and work.live != Set()"),
    ("writes-with-no-answer-settle-nothing", &[SLOT_WITHIN],
     &[FILL_1, DURABLE, STILL_OPEN, &[r#"confirms("open")"#, "commits", r#"confirms("taken")"#,
       r#"all { SLOTS.forall(s => not(freeSlot(s))), confirms("answered") }"#], PASS_1, TAKEN_OVER],
     "store.named.n == 3 and store.named.slot == 1 and book.load.whole and book.load.kept and work.live != Set()"),
    ("block-again-beside-an-unseen-attempt", &[ATTEMPTS, NOTHING_ENDS],
     &[FILL_1, UNSEEN, DURABLE, PASS_2, REMOVED_1, DURABLE, FILL_1_KEY_2],
     "disk.out.exists(w => w.place == blockAt(0) and w.data.n == J)
        and disk.flying.exists(a => a.of.place == blockAt(0) and a.of.data.n == 0 and a.n == 2)"),
    ("payload-again-behind-a-durable-remove", &[PAYLOAD],
     &[SPLIT_FILL_1, DURABLE, REMOVED_1, DURABLE, FILL_1_KEY_2_OUT],
     "log.durable == 2 and disk.out.map(w => w.place) == PARTS.map(p => payloadAt(1, p))"),
    ("invalidation-beside-a-second-use", &[FOUR_BLOCKS, NOTHING_ENDS],
     &[FILL_1, UNSEEN, DURABLE, PASS_2, INVALIDATED, DURABLE, FILL_1_KEY_2, DURABLE, BLOCK_LANDS, RESTARTED],
     "book.acked != Set() and book.load.whole and not(book.load.kept) and work.live == Set()"),
    ("granted-room-behind-the-bad-end-of-an-earlier-block", &[BAD_END],
     &[FILL_1, DURABLE, PASS_2, FILL_2, BLOCK_ERROR, RESENT, DURABLE, REMOVED_1, DURABLE, BOUND],
     "log.top == J + 1 and book.load.whole and book.load.kept and work.live != Set()"),
    ("granted-room-behind-the-bad-end-of-a-slot", &[BAD_END],
     &[FILL_1, DURABLE, PASS_2, PASS_1_OUT, &[UNITS[1], r#"fails("slot", 1, "error", true)"#], FILL_2, DURABLE,
       REMOVED_1, DURABLE, BOUND],
     "log.top == J + 1 and book.load.whole and book.load.kept and work.live != Set()"),
    ("granted-room-over-an-earlier-tenure-s-place", &[FIVE_BLOCKS],
     &[FILL_1, DURABLE, RESTARTED, &["raises"], OPENED, REMOVED_1, DURABLE, PASS_2, FILL_1_KEY_2, DURABLE, PASS_1,
       REMOVED_1, BLOCK_ERROR, RESENT, DURABLE, &["startFill(2, 1, 2)", POSTED, "insert"], DURABLE, BOUND],
     "owner.session == 3 and log.top == 2 * J + 1 and blockStands(2, 2 * J) and book.load.whole and book.load.kept
        and work.live != Set()"),
    ("bound-and-roll", &[BAD_END],
     &[FILL_1, BLOCK_ERROR, RESENT, DURABLE, REMOVED_1, DURABLE, PASS_2, BOUND, OPENED, FILL_1_KEY_2, DURABLE],
     "owner.session == 2 and log.durable == J + 1 and log.turns"),
    ("block-again-behind-a-takeover", &[BAD_END],
     &[FILL_1, PASS_2, TAKEN_OVER, OPENED, FILL_2, DURABLE, REMOVED_1, DURABLE],
     "owner.session == 2 and log.durable == J + 1 and blockStands(2, J) and disk.flying == Set()"),
    ("stop-ahead-of-the-own-suffix", &[TWO_WRITES], &[FILL_1, DURABLE, TAKEN_OVER, &["raises"], RESTARTED],
     "store.chain.length() == 1 and store.chain[0].certified == 1 and book.load.kept and work.live != Set()"),
    ("late-return", &[LATE_RETURN, NOTHING_ENDS], &[FILL_1, TAKEN_OVER, BLOCK_LANDS, RESTARTED],
     "work.live != Set() and work.live.forall(e => answer(e) == e.bytes)"),
    ("late-return-misses", &[LATE_RETURN, NOTHING_ENDS],
     &[FILL_1, TAKEN_OVER, &["startFill(1, 2, 1)", POSTED], BLOCK_LANDS, RESTARTED],
     "work.live != Set() and work.live.forall(e => answer(e) == 0)"),
    ("payload-refused-hit", &[PAYLOAD, FULL_POOL],
     &[FILL_OUT, HEADER_ERROR, &[r#"succeeds("payload", 2)"#], SPLIT_FILL_1, PAYLOAD_LANDS],
     "work.live != Set() and work.live.forall(e => answer(e) == 0)"),
    // The header's write of the first fill ends in an error and its chunk's write stays open. That one then ends in an
    // error beside the second fill, which is listed all the same.
    ("second-fill-beside-an-error-of-the-first", &[PAYLOAD],
     &[FILL_OUT, &[r#"fails("payload", 1, "error", true)"#, "startFill(2, 2, 1)", r#"fails("payload", 2, "error", true)"#,
       POSTED, r#"succeeds("payload", 2)"#, "insert"]],
     "work.withheld == Set(1) and work.live.map(e => e.bytes) == Set(2) and work.live.forall(e => answer(e) == e.bytes)"),
    ("damaged-unit-left-out", &[DAMAGED_SLOT, NOTHING_ENDS],
     &[FILL_1, DURABLE, FILL_2, DURABLE, PASS_OUT, RESTARTED, PASS_2, UNIT_LANDS, RESTARTED],
     r#"owner.phase == "closed" and not(book.load.whole) and work.live.size() == 1"#),
    ("clear-refused-then-taken", &[CLEARED, NOTHING_ENDS],
     &[PASS_OUT, RESTARTED, PASS_2, UNIT_LANDS, RESTARTED,
       &["clears(false)", RESTART, r#"all { owner.phase == "held", clears(true) }"#, RESTART], PASS_1, OPENED, FILL_1,
       DURABLE],
     "owner.session == 5 and owner.start == 0 and log.durable == 1"),
    ("hole-ahead-of-a-whole-block", &[FOUR_BLOCKS, NOTHING_ENDS],
     &[FILL_1, UNSEEN, DURABLE, FILL_2, DURABLE, PASS_2, REMOVED_1, DURABLE, REMOVED_2, DURABLE, BLOCK_LANDS,
       RESTARTED],
     r#"owner.phase == "held" and NamedSlotStands"#),
    ("hole-at-the-tail", &[FOUR_BLOCKS, NOTHING_ENDS],
     &[FILL_1, UNSEEN, DURABLE, FILL_2, DURABLE, PASS_2, REMOVED_1, DURABLE, BLOCK_LANDS, RESTARTED],
     "book.load.whole and not(book.load.kept)"),
];

const REPLAY_SEED: u64 = 2;
const ENDS_NOTHING: &str = "  action start = init\n  val holds = checksHold\n";
const ENDS_NOTHING_CASE: &str = concat!(
    "module displacedCase {\n  import displacedRun.*\n",
    "  action init = start\n  val safety = holds\n}\n",
);
const REPLAYED: &[&str] = &[
    "room-at-the-late-success",
    "resend-beside-its-first-attempt",
    "no-resend-behind-a-made-up-end",
    "slot-behind-a-bad-end",
    "slot-behind-an-unanswered-publication",
    "slot-behind-the-write-that-settles",
    "slot-of-a-publication-that-can-land-no-more",
    "writes-with-no-answer-settle-nothing",
    "granted-room-behind-the-bad-end-of-an-earlier-block",
    "granted-room-behind-the-bad-end-of-a-slot",
    "granted-room-over-an-earlier-tenure-s-place",
    "bound-and-roll",
    "block-again-behind-a-takeover",
    "hole-ahead-of-a-whole-block",
    "hole-at-the-tail",
];

const PLACE: &str = "PlaceHasNoEarlierWrite";
const HISTORY: &str = "HistoryStands";
const RECORDS: &str = "LoadKeepsRecords";
const SLOT: &str = "NamedSlotStands";
const WRITES_END: &[&str] = &[
    PLACE,
    HISTORY,
    SLOT,
    "PayloadStands",
    RECORDS,
    "LoadIsWhole",
];
const GATED: &str = "SecondUseIsGated";
const UNWRITTEN: &str = "NamedSlotIsNotWritten";
const OWN: &str = "LoadTakesItsOwn";
const HIT: &str = "HitIsOwn";
const TOLD: &str = "LossIsTold";

#[rustfmt::skip]
const OPEN_ROADS: &[(&str, Pairs, &[&str], &[&str])] = &[
    ("takeover-ends-nothing", NO_TAKEOVER_END, TAKEN_OVER, WRITES_END),
    ("restart-ends-nothing", NO_DISABLE, RESTARTED, &[PLACE, RECORDS, SLOT]),
    ("attached-ends-nothing", NO_END_FOREIGN, ATTACHED, &[PLACE, RECORDS, SLOT]),
];
#[rustfmt::skip]
const FALLEN: &[(&str, &str, Recipe, Recipe)] = &[
    ("place", PLACE, &[PASS_OUT], &[PASS_OUT]),
    ("history", HISTORY, &[FILL_1, PASS_2], &[OPENED, FILL_2, DURABLE, REMOVED_1, DURABLE, BLOCK_LANDS]),
    ("lost-remove", RECORDS, &[FILL_1, PASS_2],
     &[OPENED, FILL_2, DURABLE, REMOVED_1, DURABLE, BLOCK_LANDS, RESTARTED]),
    ("held-start", "LoadIsWhole", &[FILL_1, PASS_2],
     &[OPENED, FILL_2, DURABLE, REMOVED_1, DURABLE, CERTIFIED, BLOCK_LANDS, RESTARTED]),
    ("slot", SLOT, &[PASS_OUT, &[r#"fails("slot", 1, "error", true)"#]], &[PASS_2, UNIT_LANDS]),
    ("payload", "PayloadStands", &[FILL_OUT], &[OPENED, FILL_1, PAYLOAD_LANDS]),
];
#[rustfmt::skip]
const BROKEN: &[(&str, &str, Pairs, Recipe)] = &[
    ("restart-ends-no-displaced-write", PLACE, NO_TAKEOVER_END, &[PASS_OUT, TAKEN_OVER, RESTARTED, PASS_OUT]),
    ("completed-lands-later-place", PLACE, LANDS_LATER,
     &[FILL_1, UNSEEN, DURABLE, PASS_2, REMOVED_1, DURABLE, FILL_1_KEY_2]),
    ("completed-lands-later-history", HISTORY, LANDS_LATER,
     &[FILL_1, UNSEEN, DURABLE, PASS_2, FILL_2, DURABLE, REMOVED_1, DURABLE, BLOCK_LANDS]),
    ("completed-lands-later-lost-remove", RECORDS, LANDS_LATER,
     &[FILL_1, UNSEEN, DURABLE, PASS_2, FILL_2, DURABLE, REMOVED_1, DURABLE, BLOCK_LANDS, RESTARTED]),
    ("completed-lands-later-held-start", "LoadIsWhole", LANDS_LATER,
     &[FILL_1, UNSEEN, DURABLE, PASS_2, FILL_2, DURABLE, REMOVED_1, DURABLE, CERTIFIED, BLOCK_LANDS, RESTARTED]),
    ("completed-lands-later-slot", SLOT, LANDS_LATER,
     &[PASS_OUT, &[r#"hides("slot", 1)"#], UNITS, ANSWERED, PASS_1, PASS_2, UNIT_LANDS]),
    ("completed-lands-later-payload", "PayloadStands", LANDS_LATER,
     &[FILL_OUT, &[r#"hides("payload", 1)"#, POSTED, "insert"], DURABLE, REMOVED_1, DURABLE, PASS_2, FILL_1_KEY_2,
       PAYLOAD_LANDS]),
];

const STOPS: &str = "pure def stopsReuse(end: str): bool = true";
const OPENS_RESEND: &str = r#"pure def opensResend(end: str): bool = end == "error""#;
const HEADER: &str = "found.key == e.key and found.version == e.version and found.word == e.word and found.session == e.session";
const MISTAKEN: &[&str] = &[
    "startPass(2, log.top)",
    UNITS[1],
    r#"fails("slot", 1, "made up", true)"#,
];
const FAILED: &[&str] = &[
    "startPass(2, log.top)",
    UNITS[1],
    r#"fails("slot", 1, "error", true)"#,
];
const ONE_CHILD: &[&str] = &["startPass(2, log.top)", UNITS[0], "abandonPass"];
const STILL_OPEN: &[&str] = &[
    "startPass(2, log.top)",
    UNITS[0],
    UNITS[1],
    r#"publish("open")"#,
];
const CONFIRMED: &[&str] = &[r#"confirms("answered")"#];
const UNANSWERED: &[&str] = &[
    "startPass(2, log.top)",
    UNITS[0],
    UNITS[1],
    r#"publish("taken")"#,
];
const EARLY_CUT: &[&str] = &["startPass(2, 0)", UNITS[0], UNITS[1], ANSWERED[0]];
const GRANT: &str = "if (l.turns) l.durable else owner.start";

/// A mutant's history runs under the bounds and the switches of the search that its third field names.
#[rustfmt::skip]
const MUTANTS: &[(&str, &str, &str, Recipe, forms::Mutation)] = &[
    ("slot-behind-a-made-up-completion", GATED, "bad-end", &[MISTAKEN, PASS_OUT],
     (STOPS, r#"pure def stopsReuse(end: str): bool = end != "made up""#)),
    ("slot-behind-an-error-status", GATED, "bad-end", &[FAILED, PASS_OUT],
     (STOPS, r#"pure def stopsReuse(end: str): bool = end != "error""#)),
    ("slot-past-the-bad-end-of-a-block", GATED, "bad-end", &[FILL_1, BLOCK_ERROR, PASS_2, PASS_1_OUT],
     ("log.turns or not(work.wrote.contains(s))", "log.turns or PARTS.forall(p => book.doubt.get(slotAt(s, p)) == 0)")),
    ("slot-published-behind-a-bad-end", GATED, "bad-end",
     &[FILL_1, PASS_2, PASS_1_OUT, UNITS, BLOCK_ERROR, ANSWERED],
     ("admits(cut), reuses(work.pass.slot), tick", "admits(cut), tick")),
    ("slot-with-a-child-open", GATED, "slot-within", &[ONE_CHILD, PASS_OUT],
     (r#"log.turns and not(outOn("slot", work.pass.slot))"#, "log.turns")),
    ("slot-of-an-unanswered-publication", GATED, "slot-within", &[UNANSWERED, PASS_OUT],
     ("else work.possible.union(Set(work.pass.slot))", "else work.possible")),
    ("settled-by-a-write-with-no-answer", UNWRITTEN, "slot-within", &[STILL_OPEN, &[r#"confirms("open")"#], PASS_OUT],
     (r#"pure def settles(end: str): bool = end == "answered""#, "pure def settles(end: str): bool = true")),
    ("settled-to-the-other-slot", UNWRITTEN, "slot-within", &[UNANSWERED, CONFIRMED, PASS_OUT],
     ("if (settles(end)) namedSlots else", "if (settles(end)) SLOTS.exclude(namedSlots) else")),
    ("room-behind-the-bad-end-of-another-block", GATED, "bad-end",
     &[FILL_1, DURABLE, PASS_OUT, UNITS, FILL_2, BLOCK_ERROR, ANSWERED], (GRANT, "l.durable")),
    ("room-over-a-block-that-ended-badly", GATED, "bad-end", &[FILL_1, BLOCK_ERROR, PASS_2],
     (GRANT, "if (l.turns) l.durable else if (l.again) l.durable + 1 else owner.start")),
    ("resend-clears-the-bad-end", GATED, "bad-end", &[FILL_1, BLOCK_ERROR, RESENT, DURABLE, PASS_2],
     ("queue: log.queue.tail(), sent: 0 }", "queue: log.queue.tail(), sent: 0, turns: true }")),
    ("room-over-a-block-still-out", GATED, "bad-end", &[FILL_1, PASS_2],
     (GRANT, "if (l.turns) l.cut else owner.start")),
    ("block-ahead-of-the-cut", GATED, "bad-end", &[FILL_1, DURABLE, REMOVED_1, DURABLE, FILL_1_KEY_2],
     ("def roomFor(lsn: int): bool = lsn < log.given", "def roomFor(lsn: int): bool = true")),
    ("unanswered-publication-gives-room", GATED, "bad-end", &[FILL_1, DURABLE, STILL_OPEN],
     ("if (answered) granted({ ...log, cut: cut }) else log", "granted({ ...log, cut: cut })")),
    ("payload-ahead-of-the-durable-remove", GATED, "payload", &[SPLIT_FILL_1, DURABLE, REMOVED_1, FILL_1_KEY_2_OUT],
     ("log.queue[i].kind == \"ins\" or log.queue[i].entry.unit != u", "true")),
    ("payload-over-a-live-entry", GATED, "payload", &[SPLIT_FILL_1, DURABLE, FILL_1_KEY_2_OUT],
     ("    work.live.forall(e => e.unit != u),\n", "")),
    ("payload-beside-an-open-command", GATED, "payload-no-end", &[FILL_OUT, HEADER_ERROR, FILL_OUT],
     ("not(outOn(\"payload\", u)), ", "")),
    ("resend-behind-a-made-up-end", "ResendHoldsTheSameBytes", "bad-end",
     &[FILL_1, &[r#"fails("block", 1, "made up", true)"#], RESENT],
     (OPENS_RESEND, "pure def opensResend(end: str): bool = true")),
    ("resend-of-other-bytes", "ResendHoldsTheSameBytes", "bad-end", &[FILL_1, BLOCK_ERROR, RESENT],
     ("pure def resent(r: Record): Record = r", r#"pure def resent(r: Record): Record = { ...r, kind: "rem" }"#)),
    ("block-read-without-its-session", OWN, "cleared-no-end",
     &[FILL_1, PASS_OUT, RESTARTED, PASS_2, UNIT_LANDS, RESTARTED, &["clears(true)", RESTART], PASS_1, OPENED, FILL_2,
       DURABLE, BLOCK_LANDS, RESTARTED],
     ("pure val CHECKS_SESSION = true", "pure val CHECKS_SESSION = false")),
    ("block-read-without-its-place", OWN, "bad-end",
     &[FILL_1, DURABLE, PASS_2, REMOVED_1, DURABLE, FILL_1_KEY_2, TAKEN_OVER],
     ("pure val CHECKS_LSN = true", "pure val CHECKS_LSN = false")),
    ("unit-read-without-its-publication", OWN, "slot-across-no-end",
     &[FILL_1, PASS_OUT, TAKEN_OVER, PASS_2, UNIT_LANDS, RESTARTED],
     ("pure val CHECKS_PUBLICATION = true", "pure val CHECKS_PUBLICATION = false")),
    ("payload-read-without-its-session", HIT, "late-return-no-end",
     &[FILL_OUT, TAKEN_OVER, OPENED, FILL_1, PAYLOAD_LANDS],
     (HEADER, "found.key == e.key and found.version == e.version and found.word == e.word")),
    ("payload-read-without-its-key", HIT, "late-return-no-end",
     &[FILL_OUT, TAKEN_OVER, OPENED, FILL_1_KEY_2, PAYLOAD_LANDS],
     (HEADER, "found.version == e.version and found.word == e.word")),
    ("chunk-read-without-its-checksum", HIT, "payload-no-end",
     &[FILL_OUT, TAKEN_OVER, OPENED, FILL_1_KEY_2_OUT, &[POSTED, r#"succeeds("payload", 2)"#, "insert",
       r#"lands("payload", 1, 2)"#]],
     ("pure val CHECKS_CHUNK = true", "pure val CHECKS_CHUNK = false")),
    ("page-unread-at-the-load", "InvalidationHolds", "two-writes", &[FILL_1, DURABLE, INVALIDATED, TAKEN_OVER],
     ("pure val READS_PAGES = true", "pure val READS_PAGES = false")),
    ("acknowledged-ahead-of-the-page", "InvalidationHolds", "two-writes", &[FILL_1, DURABLE, INVALIDATED, TAKEN_OVER],
     ("pages: store.pages.union(Set(name(e)))", "pages: store.pages")),
    ("closed-journal-takes-a-fill", RECORDS, "two-writes", &[TAKEN_OVER, FILL_1, DURABLE, RESTARTED],
     (r#"def takesRecords: bool = owner.phase == "open""#, "def takesRecords: bool = running")),
    ("last-suffix-read-to-its-certified-end", RECORDS, "two-writes", &[FILL_1, DURABLE, TAKEN_OVER],
     ("else suffixes[k - 1].end)", "else suffixes[k - 1].certified)")),
    ("own-suffix-ahead-of-the-raised-end", RECORDS, "two-writes", &[FILL_1, DURABLE, TAKEN_OVER, OPENED, RESTARTED],
     ("store.named != NO_CHECKPOINT, endStands, log.top", "store.named != NO_CHECKPOINT, log.top")),
    ("whole-block-behind-a-hole-unread", TOLD, "four-blocks-no-end",
     &[FILL_1, UNSEEN, DURABLE, FILL_2, DURABLE, PASS_2, REMOVED_1, DURABLE, REMOVED_2, DURABLE, BLOCK_LANDS,
       RESTARTED],
     ("\n      or firstHole(k).to(until(k) - 1).exists(l => good(k, l))", "")),
    ("certified-end-unread", TOLD, "four-blocks-no-end",
     &[FILL_1, UNSEEN, DURABLE, PASS_2, FILL_2, DURABLE, REMOVED_1, DURABLE, CERTIFIED, BLOCK_LANDS, RESTARTED],
     ("firstHole(k) < suffixes[k - 1].certified\n      or ", "")),
    ("suffix-dropped-at-a-missed-tail", TOLD, "four-blocks-no-end",
     &[FILL_1, DURABLE, FILL_2, UNSEEN, DURABLE, PASS_2, REMOVED_1, DURABLE, REMOVED_2, DURABLE,
       &[r#"lands("block", 1, 1)"#], RESTARTED],
     ("from(k).to(firstHole(k) - 1)\n", "from(k).to(if (firstHole(k) < until(k)) from(k) - 1 else firstHole(k) - 1)\n")),
    ("journal-unread-beside-a-bad-unit", TOLD, "damaged-slot-no-end",
     &[FILL_1, DURABLE, PASS_OUT, RESTARTED, PASS_2, OPENED, REMOVED_1, DURABLE, &[r#"lands("slot", 2, 2)"#],
       RESTARTED],
     ("without(rows.union(", "without(if (slotDamage) rows else rows.union(")),
    ("earlier-suffix-read-past-its-end", "BarredStaysOut", "late-return-no-end",
     &[FILL_1, TAKEN_OVER, OPENED, BLOCK_LANDS, RESTARTED],
     ("if (k < count) suffixes[k - 1].certified else ", "")),
    ("publication-below-an-inherited-end", "PublicationDropsEarlier", "two-writes", &[FILL_1, TAKEN_OVER, EARLY_CUT],
     ("def admits(cut: int): bool = cut >= leastCut", "def admits(cut: int): bool = true")),
];

fn settings(laid: &[Pairs]) -> Settings {
    let mut settings = Settings::default();
    for &(name, value) in laid.iter().copied().flatten() {
        settings.insert(name.into(), value.into());
    }
    settings
}

fn broken(name: String, invariant: &str, laid: &[Pairs], recipe: &[&[&'static str]]) -> CaseFields {
    let recipe: Vec<String> = recipe.concat().into_iter().map(String::from).collect();
    let mut settings = settings(laid);
    settings.insert("COUNTED".into(), "true".into());
    CaseFields {
        invariant: Some(invariant.into()),
        settings,
        expected: Expected::Violation,
        trace: Some(Integer::from(recipe.len() + 1)),
        recipe,
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
    }
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?];
    for &(name, invariant, laid) in SEARCHES {
        let larger = LARGER.iter().find(|search| search.0 == name);
        cases.push(Case::try_from(CaseFields {
            invariant: Some(invariant.into()),
            settings: settings(laid),
            deadline: larger.map(|search| search.1.into()),
            ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-{name}"))
        })?);
    }
    for &(name, laid, recipe, outcome) in RUNS {
        let run = broken(format!("reach-{name}"), "unreached", laid, recipe);
        let turn = run.recipe.len();
        cases.push(Case::try_from(CaseFields {
            extra: format!("  val unreached = not(turn == {turn} and {outcome})\n"),
            ..run
        })?);
    }
    for &(road, held, start, rules) in OPEN_ROADS {
        for &(name, invariant, ahead, behind) in FALLEN {
            if !rules.contains(&invariant) {
                continue;
            }
            let recipe = [ahead, &[start], behind].concat();
            let name = format!("{road}-{name}");
            let case = broken(name, invariant, &[RECIPE_BOUNDS, held], &recipe);
            cases.push(Case::try_from(case)?);
        }
    }
    for &(name, invariant, held, recipe) in BROKEN {
        let case = broken(name.into(), invariant, &[RECIPE_BOUNDS, held], recipe);
        cases.push(Case::try_from(case)?);
    }
    for &(name, invariant, root, recipe, (old, new)) in MUTANTS {
        let laid = SEARCHES.iter().find(|search| search.0 == root);
        let &(_, _, laid) = laid.ok_or_else(|| Refusal(format!("{name}: no search {root}")))?;
        let mutant = broken(format!("mutant-{name}"), invariant, laid, recipe);
        cases.push(Case::try_from(CaseFields {
            mutations: vec![(old.into(), new.into())],
            ..mutant
        })?);
    }
    cases.push(Case::try_from(CaseFields {
        command: Command::Replay,
        ..forms::declaration(FAMILY_NAME, format!("{FAMILY_NAME}-replay"))
    })?);
    Ok(cases)
}

struct Replayed {
    name: &'static str,
    recipe: Vec<&'static str>,
    constants: String,
    ends: bool,
}

fn replayed() -> impl Iterator<Item = Replayed> {
    REPLAYED.iter().map(|&name| {
        let run = RUNS.iter().find(|run| run.0 == name);
        let &(_, laid, recipe, _) = run.unwrap_or_else(|| panic!("no run is named {name}"));
        let mut bound = settings(laid);
        bound.insert("COUNTED".into(), "true".into());
        Replayed {
            name,
            recipe: recipe.concat(),
            constants: forms::binding_text(&Settings::overlaid(CONSTANTS, &bound)),
            ends: !laid.contains(&NOTHING_ENDS),
        }
    })
}

pub(crate) fn writer_traces() -> Vec<fixtures::Trace> {
    let trace = |run: Replayed| {
        let frame = grouped(Some(&run.recipe));
        let case = match run.ends {
            true => module("displacedCase", FAMILY_NAME, &run.constants, &frame),
            false => {
                let named = format!("{frame}{ENDS_NOTHING}");
                module("displacedRun", FAMILY_NAME, &run.constants, &named) + ENDS_NOTHING_CASE
            }
        };
        let meta = vec![("constants", Value::String(run.constants.as_str().into()))];
        let recipe = run.recipe.into_iter().map(String::from).collect();
        fixtures::Trace::directed(run.name.into(), REPLAY_SEED, recipe, case, meta)
    };
    replayed().map(trace).collect()
}

fn declaration() -> Result<Declaration, Refusal> {
    let traces = replayed().map(|run| {
        let mut metadata = Object::new();
        let actions = run.recipe.iter();
        let actions = actions.map(|&action| Value::String(action.into()));
        metadata.insert("recipe", Value::Array(actions.collect()));
        let seed = format!("{REPLAY_SEED:#x}");
        metadata.insert("seed", Value::String(seed.as_str().into()));
        metadata.insert("steps", Value::Integer(run.recipe.len().into()));
        metadata.insert("constants", Value::String(run.constants.as_str().into()));
        Trace::new(run.name, "displaced.qnt", metadata)
    });
    Declaration::new(FIXTURES, FAMILY_NAME, traces.collect::<Result<_, _>>()?)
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
    argv: |case, quint, directory, port, _| match case.fields().command {
        Command::Replay => Ok(forms::replay_argv(REPLAY_TEST)),
        _ => forms::instance_argv(case, quint, directory, port, FAMILY_NAME),
    },
    binds_traces: Traces::Bound(|_| declaration()),
};
