use std::sync::atomic::Ordering;

use super::loads::{
    Answer, Ask, Begins, Bound, End, Load, Pace, Peer, Planned, Waits, clock, tenure,
};
use super::loads_tape::{Marked, Played, Plays, Road, Sections, Write, right, samples};
use super::loads_tests::{BEGIN, CLASSES, Flagged, STORAGE_PRESSURE, Scripted, answered, beside};
use super::ops::{BLOCK, BLOCKS, Compare, Op, Pool, Request};
use super::samples::FILE_LIMIT;
use super::tape::Tape;
use super::timed::Row;

const TAPE: &str = "\
{\"form\":1,\"kind\":\"hdd\",\"seed\":7,\"workload_sha256\":\"0000000000000000000000000000000000000000000000000000000000000000\"}
{\"section\":\"load\",\"rows\":3}
[null,\"fill\",0,0,1]
[null,\"fill\",1,1,1]
[null,\"fill\",2,0,1]
{\"section\":\"open\",\"rows\":4,\"rate\":1000}
[0,\"get\",1,1,1]
[1000,\"get\",3,0,1]
[2000,\"get\",3,0,1]
[3000,\"get\",0,0,1]
{\"section\":\"saturation\",\"rows\":3}
[null,\"get\",2,0,1]
[null,\"get\",0,0,1]
[null,\"get\",2,0,1]
";

fn tape() -> Tape {
    Tape::parse(TAPE).expect("the tape")
}

fn plays(ceiling: u64, flood: bool) -> Plays {
    Plays { ceiling, flood }
}

fn load(tape: &Tape) -> Load {
    let pool = Pool::drawn(7, 8_448, BLOCKS * BLOCK).expect("a pool");
    let (laid, asked) = (tape.load(), tape.saturation());
    Load::new(laid, asked, CLASSES.to_vec(), pool, Compare::Whole, 1_000).expect("a load")
}

fn played(peer: impl Peer) -> (Option<String>, String, bool) {
    let tape = tape();
    let sections = Sections::of(&tape, 2, plays(2, false), false).expect("the sections");
    let (mut load, asks) = (load(&tape), sections.asks());
    let flags = Flagged::default();
    let marked = Marked::over(&flags);
    let mut peer = Played::over(&marked, peer, true);
    let life = || {
        flags.live.store(true, Ordering::SeqCst);
        while !flags.stop.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        Ok(())
    };
    let waits = Waits {
        clock: &clock,
        wait_ns: 10_000_000_000,
    };
    let offered: Vec<Ask<'_>> = asks.iter().map(|&(_, ask)| ask).collect();
    let ran = tenure(
        &marked,
        life,
        &mut peer,
        &mut load,
        &offered,
        &waits,
        beside(),
    );
    let (_, rounds) = peer.done();
    let to = (tape.header(), "one", FILE_LIMIT);
    let samples = samples(to, &asks, &CLASSES, &rounds).expect("the samples");
    (ran.cut, samples.text().to_owned(), samples.whole())
}

fn scripted(steady: impl Fn(usize, &Planned) -> Answer + Send) -> impl Peer {
    Scripted::new(move |round, index, send: &Planned| match round {
        0 => answered(send, 10_000 * index as u64, 890_000),
        1 => steady(index, send),
        _ => answered(send, 1_000 * index as u64, 40_000),
    })
}

fn steady(index: usize, send: &Planned) -> Answer {
    match index {
        1 => Answer {
            end_kind: End::Miss,
            ..answered(send, 0, 30_000)
        },
        2 => answered(send, 30_500, 100_000),
        4 => Answer {
            end_kind: End::Refused(STORAGE_PRESSURE),
            ..answered(send, 0, 40_000)
        },
        _ => answered(send, 0, 40_000),
    }
}

const HEAD: &str = "{\"form\":1,\"kind\":\"hdd\",\"seed\":7,\"workload_sha256\":\"0000000000000000000000000000000000000000000000000000000000000000\",\"run\":\"one\"}\n";
const LOADED: &str = "\
{\"phase\":\"load\",\"begin_us\":5000}
[5000,5000,5890,\"fill\",0,936,\"acked\"]
[5010,5010,5900,\"fill\",1,8192,\"acked\"]
[5020,5020,5910,\"fill\",2,936,\"acked\"]
{\"phase\":\"load\",\"end_us\":5910}
";
const STEADY: &str = "\
{\"phase\":\"steady\",\"begin_us\":5000}
[5000,5000,5040,\"get\",1,8192,\"hit\"]
[6000,6000,6030,\"get\",3,936,\"miss\"]
[6000,6030,6130,\"fill\",3,936,\"acked\"]
[7000,7000,7040,\"get\",3,936,\"hit\"]
[8000,8000,8040,\"get\",0,936,\"refused\"]
{\"phase\":\"steady\",\"end_us\":8040}
";
const SATURATED: &str = "\
{\"phase\":\"saturation\",\"begin_us\":5000}
[5000,5000,5040,\"get\",2,936,\"hit\"]
[5001,5001,5041,\"get\",0,936,\"hit\"]
[5002,5002,5042,\"get\",2,936,\"hit\"]
[5003,5003,5043,\"get\",2,936,\"hit\"]
[5004,5004,5044,\"get\",0,936,\"hit\"]
{\"phase\":\"saturation\",\"end_us\":5044}
";

#[test]
fn a_tape_plays_through_the_tenure_and_its_answers_stand_in_the_samples_form() {
    let (cut, text, whole) = played(scripted(|index, send| match index {
        4 => answered(send, 0, 40_000),
        _ => steady(index, send),
    }));
    assert_eq!((cut, whole), (None, true));
    let steady = STEADY.replace("\"refused\"", "\"hit\"");
    assert_eq!(text, [HEAD, LOADED, &steady, SATURATED].concat());
}

#[test]
fn a_hit_on_the_bytes_of_a_refused_fill_is_mismatched() {
    let (cut, text, _) = played(scripted(|index, send| match index {
        2 => Answer {
            end_kind: End::Refused(STORAGE_PRESSURE),
            ..answered(send, 30_500, 100_000)
        },
        _ => steady(index, send),
    }));
    let refused = "steady: send 2, a counted fill, was refused StoragePressure";
    assert_eq!(cut.as_deref(), Some(refused));
    let served = "[7000,7000,7040,\"get\",3,936,\"hit\"]";
    let steady = STEADY
        .replace("3,936,\"acked\"", "3,936,\"refused\"")
        .replace(served, &served.replace("hit", "mismatched"));
    assert_eq!(text, [HEAD, LOADED, &steady].concat());
}

struct Short<P>(P, usize);

impl<P: Peer> Peer for Short<P> {
    fn bound(&mut self, bound: Bound) {
        self.0.bound(bound);
    }

    fn ready(&mut self) -> Result<bool, String> {
        self.0.ready()
    }

    fn offer_from(&mut self, sends: &[Planned], begins: Begins<'_>) -> Result<u64, String> {
        self.1 += 1;
        self.0.offer_from(sends, begins)
    }

    fn take(&mut self, into: &mut Vec<Answer>) -> Result<bool, String> {
        let whole = self.0.take(into)?;
        if self.1 == 2 {
            into.truncate(2);
            return Err("the peer's thread ended".to_owned());
        }
        Ok(whole)
    }

    fn most(&self) -> (u32, u32, u32) {
        self.0.most()
    }
}

#[test]
fn a_run_cut_inside_a_phase_leaves_that_phase_open_behind_its_answered_rows() {
    let (cut, text, whole) = played(Short(scripted(steady), 0));
    assert_eq!(cut.as_deref(), Some("the peer's thread ended"));
    let answered: String = STEADY.split_inclusive('\n').take(3).collect();
    assert_eq!((text, whole), ([HEAD, LOADED, &answered].concat(), false));
}

#[test]
fn a_new_key_s_first_get_alone_plans_a_fill_and_the_saturation_counts_ahead() {
    let tape = tape();
    let sections = Sections::of(&tape, 60, plays(611, true), false).expect("the sections");
    let row = |offset_us, op, key, class| Row {
        offset_us: Some(offset_us),
        request: Request {
            op,
            key,
            version: 1,
            class,
        },
    };
    let steady = [
        row(0, Op::Get, 1, 1),
        row(1_000, Op::Get, 3, 0),
        row(1_000, Op::Fill, 3, 0),
        row(2_000, Op::Get, 3, 0),
        row(3_000, Op::Get, 0, 0),
    ];
    let asks = [
        ("load", Ask::Standing),
        (
            "steady",
            Ask::Given {
                name: "steady",
                sends: &steady,
                flood: true,
            },
        ),
        (
            "saturation",
            Ask::Hits {
                pace: Pace::Closed,
                sends: 42_159,
            },
        ),
    ];
    assert_eq!(sections.asks(), asks);
    assert!(Sections::of(&tape, 60, plays(0, false), false).is_err());
    assert!(Sections::of(&tape, 60, plays(u64::MAX, false), false).is_err());
    assert_eq!(
        Sections::of(&tape, 0, plays(611, false), false)
            .expect("no saturation")
            .asks()
            .len(),
        2
    );
}

#[test]
fn a_hit_is_right_at_a_version_that_the_key_held_between_the_get_s_start_and_its_end() {
    let (old, new) = ((0, 8), (64, 8));
    let wrote = |body, began, end, ended| Write {
        body,
        began,
        end,
        ended,
    };
    let first = wrote(old, 10, 20, End::Stored);
    let then = |ended| [first, wrote(new, 30, 40, ended)];
    let stored = then(End::Stored);
    let refused = then(End::Refused(STORAGE_PRESSURE));
    let unknown = then(End::Unanswered);
    let crossed = [first, wrote(new, 15, 25, End::Stored)];
    for (writes, get, rights) in [
        (&stored, (5, 9), (false, false)),
        (&stored, (12, 15), (true, false)),
        (&stored, (21, 29), (true, false)),
        (&stored, (35, 36), (true, true)),
        (&stored, (38, 50), (true, true)),
        (&stored, (41, 50), (false, true)),
        (&refused, (41, 50), (true, false)),
        (&unknown, (21, 29), (true, false)),
        (&unknown, (41, 50), (true, true)),
        (&crossed, (30, 40), (true, true)),
    ] {
        let read = (right(writes, old, get), right(writes, new, get));
        assert_eq!(read, rights, "{writes:?} {get:?}");
    }
    assert!(right(&[], old, (0, 1)));
}

#[test]
fn the_word_that_plays_a_tape_reads_strictly() {
    assert_eq!(Plays::worded("tape:611"), Some(plays(611, false)));
    assert_eq!(Plays::worded("flood:42"), Some(plays(42, true)));
    for word in [
        "tape",
        "tape:",
        "tape:0",
        "tape:06",
        "tape:+6",
        "flood:6:1",
        "steady:6",
    ] {
        assert_eq!(Plays::worded(word), None, "{word}");
    }
    let road = |word: &str| Road::worded(word);
    assert_eq!(road("restart:64"), Some(Road::Restart { fills: 64 }));
    assert_eq!(
        road("tape:611").and_then(Road::plays),
        Some(plays(611, false))
    );
    assert_eq!(road("restart:64").and_then(Road::plays), None);
    for word in [
        "restart",
        "restart:",
        "restart:0",
        "restart:064",
        "restart:+4",
        "restart:4:4",
        "warm:4",
    ] {
        assert_eq!(road(word), None, "{word}");
    }
}

const NEW: u64 = 64;

/// A tape of three laid keys whose open section asks each of 64 new keys once, with a get of key 0 ahead of them where
/// `laid` is set.
fn new_keys(laid: bool) -> Tape {
    let head = HEAD.replace(",\"run\":\"one\"", "");
    let load: String = (0..3)
        .map(|key| format!("[null,\"fill\",{key},0,1]\n"))
        .collect();
    let first = laid.then_some(0);
    let asked = first.into_iter().chain(3..3 + NEW).enumerate();
    let open: String = asked
        .map(|(at, key)| format!("[{},\"get\",{key},0,1]\n", at * 1_000))
        .collect();
    let rows = NEW + u64::from(laid);
    let text = format!(
        "{head}{{\"section\":\"load\",\"rows\":3}}\n{load}{{\"section\":\"open\",\"rows\":{rows},\"rate\":1000}}\n{open}{{\"section\":\"saturation\",\"rows\":3}}\n{}",
        "[null,\"get\",0,0,1]\n".repeat(3)
    );
    Tape::parse(&text).expect("the tape")
}

#[test]
fn a_tape_that_asks_no_laid_key_plays_its_fills_alone_and_a_mix_plays_each_behind_its_get() {
    let sends = |laid: bool, full: bool| {
        let tape = new_keys(laid);
        let sections = Sections::of(&tape, 0, plays(2, false), full).expect("the sections");
        let (load, asks) = (load(&tape), sections.asks());
        let mut load = if full { load.filling(0) } else { load };
        load.phase(asks[0].1).expect("the lay");
        let sends = load.phase(asks[1].1).expect("the open section").sends;
        let counted = |op: Op| sends.iter().filter(|send| send.op == op).count() as u64;
        let counts = (counted(Op::Fill), counted(Op::Get), sections.left_out());
        (counts, sends)
    };
    assert_eq!(sends(false, true).0, (NEW, 0, NEW));
    assert_eq!(sends(true, true).0, (NEW + 1, NEW + 1, 0));
    let (alone, fills) = sends(false, false);
    assert_eq!(alone, (NEW, 0, NEW));
    assert!(fills.iter().all(|fill| !fill.behind));
    let due = |at: usize| at as u64 * 1_000_000;
    assert!(
        fills
            .iter()
            .enumerate()
            .all(|(at, fill)| fill.at == due(at))
    );

    let (mix, sends) = sends(true, false);
    assert_eq!(mix, (NEW, NEW + 1, 0));
    assert!(!sends[0].behind && sends[0].op == Op::Get);
    for (at, pair) in sends[1..].as_chunks::<2>().0.iter().enumerate() {
        let [get, fill] = pair;
        assert_eq!(
            (get.op, fill.op, get.behind, fill.behind),
            (Op::Get, Op::Fill, false, true)
        );
        assert_eq!(
            (get.key, get.at, fill.at),
            (fill.key, due(at + 1), due(at + 1))
        );
    }
}
