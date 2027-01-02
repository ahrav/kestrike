//! The tries record over a scripted call and clock, with the pause a seam, and over the simulated rig.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::cell::channel::{Call, Remote, Replied, Reply, SOCKET};
use super::super::cell::commands::{self, Seen, filled_line, own_euid};
use super::super::cell::exercise::{Exercise, FILL_RESERVE, SCAN_ENTRIES, record_name, reserved};
use super::super::cell::ledger::{Book, Header as Cover, LEDGER};
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Act, Pattern as Acts};
use super::super::cell::rules::Opening;
use super::super::cell::said::{Deferred, waiting};
use super::super::cell::sim::{CYCLE, RUN};
use super::super::cell::state;
use super::commands_tests::{Raised, SPAN};
use super::crash::{Timing, filling};
use super::crash_tests::{Cycle, tenure_over, untouched};
use super::endings::{self, Ended, Ending, Phase};
use super::hold::Journal;
use super::instant::Instant as State;
use super::instants::{Given, Instant, line};
use super::ops::{PLANT, Plant};
use super::ops_tests::{fill, get, invalidate};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, SEED, rig, shape, tenured_by};
use super::pass::Stage;
use super::tries::{
    ANOTHER, DEFAULT_BOUND_MS, DEFAULT_PAUSE_MS, Dial, Fill, Header, Inputs, MAX_BOUND_MS,
    MAX_PAUSE_MS, NAME, RECORD_LIMIT, Read, Seams, Tried, Tries, Try, UNWOUND, filed, read,
    read_within,
};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::owner_fixture::TestPlatform;

/// The session of the scripted fills' open record, and the ordinal of their start.
const OWN: u64 = (7 << 32) + 2;
const START: u64 = 2;
/// The microseconds that a scripted call and a scripted dial take on the scripted clock.
const CALL_US: u64 = 100;
const DIAL_US: u64 = 40;
/// The microseconds that the clock of a fill over the simulated rig steps at each reading.
const STEP_US: u64 = 100;

/// What a scripted call returns to its next request. `Ended` wrote its request whole and got no reply;
/// `Unwritten` ended ahead of the request's write, so it runs no hook.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Acked,
    Refused,
    Under(u64, Replied),
    Ended(&'static str),
    Unwritten(&'static str),
    Unwinds,
}

/// What a scripted journal does at its next append or sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    AppendFails,
    SyncFails,
    AppendUnwinds,
    SyncUnwinds,
}

/// A reading of the scripted clock that is no plain one: none, one that lies this far ahead of the clock, or
/// an unwind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Odd {
    Absent,
    Back(u64),
    Unwinds,
}

/// The scripted world of one fill: a state directory, a clock that a call, a dial, a pause and a planted
/// sync advance, the answers of the call and of the dial, and what each was asked.
struct World {
    setup: Setup,
    now: Rc<Cell<u64>>,
    reads: Cell<usize>,
    odd: RefCell<BTreeMap<usize, Odd>>,
    paused: RefCell<Vec<Duration>>,
    answers: RefCell<VecDeque<Answer>>,
    asked: RefCell<Vec<Request>>,
    hooks: Cell<u64>,
    dials: Cell<u64>,
    dialled: RefCell<VecDeque<Result<(), &'static str>>>,
    /// The fault of the journal, at the append of this count among the world's appends, the header's the
    /// first, or at that append's sync.
    fault: Rc<Cell<Option<(u64, Fault)>>>,
    appends: Rc<Cell<u64>>,
    /// The microseconds that each sync takes on the scripted clock.
    sync_us: Rc<Cell<u64>>,
    /// The microseconds that the dial takes on the scripted clock.
    dial_us: Cell<u64>,
    /// The host shows no boot id and another time namespace than its own.
    hostless: Cell<bool>,
}

impl World {
    fn new(answers: &[Answer]) -> Self {
        Self {
            setup: owner_setup(),
            now: Rc::new(Cell::new(1_000_000)),
            reads: Cell::new(0),
            odd: RefCell::new(BTreeMap::new()),
            paused: RefCell::new(Vec::new()),
            answers: RefCell::new(answers.iter().cloned().collect()),
            asked: RefCell::new(Vec::new()),
            hooks: Cell::new(0),
            dials: Cell::new(0),
            dialled: RefCell::new(VecDeque::new()),
            fault: Rc::new(Cell::new(None)),
            appends: Rc::new(Cell::new(0)),
            sync_us: Rc::new(Cell::new(0)),
            dial_us: Cell::new(DIAL_US),
            hostless: Cell::new(false),
        }
    }

    fn dir(&self) -> &Path {
        &self.setup.state
    }

    fn clock(&self) -> Option<u64> {
        let at = self.reads.replace(self.reads.get() + 1);
        match self.odd.borrow().get(&at) {
            Some(Odd::Absent) => None,
            Some(Odd::Back(by)) => Some(self.now.get() - by),
            Some(Odd::Unwinds) => panic!("the clock unwinds"),
            None => Some(self.now.get()),
        }
    }

    fn pause(&self, pace: Duration) {
        self.paused.borrow_mut().push(pace);
        self.now.set(self.now.get() + pace.as_micros() as u64);
    }

    fn journal(&self, dir: &Path, name: &str) -> io::Result<Box<dyn Journal>> {
        Ok(Box::new(Faulty {
            file: filed(dir, name)?,
            appends: Rc::clone(&self.appends),
            fault: Rc::clone(&self.fault),
            now: Rc::clone(&self.now),
            sync_us: Rc::clone(&self.sync_us),
        }))
    }

    fn dial(&self) -> Result<Scripted<'_>, String> {
        self.dials.set(self.dials.get() + 1);
        self.now.set(self.now.get() + self.dial_us.get());
        match self.dialled.borrow_mut().pop_front() {
            Some(Err("unwinds")) => panic!("the dial unwinds"),
            Some(Err(why)) => Err(why.to_owned()),
            _ => Ok(Scripted(self)),
        }
    }

    /// The lines of the world's record, as its reader takes them.
    fn read(&self) -> Read {
        read(self.dir()).unwrap().expect("the fill's record")
    }

    /// The tries of the record's one fill.
    fn tries(&self) -> Vec<Try> {
        let mut read = self.read();
        assert_eq!(read.parts.len(), 1, "one fill: {read:?}");
        read.parts.remove(0).tries
    }
}

/// The record's file with the world's planted fault, and each sync takes the world's time on the scripted
/// clock.
struct Faulty {
    file: Box<dyn Journal>,
    appends: Rc<Cell<u64>>,
    fault: Rc<Cell<Option<(u64, Fault)>>>,
    now: Rc<Cell<u64>>,
    sync_us: Rc<Cell<u64>>,
}

impl Faulty {
    /// The fault that stands at the world's last append.
    fn due(&self) -> Option<Fault> {
        let (at, fault) = self.fault.get()?;
        (at == self.appends.get()).then_some(fault)
    }
}

impl Journal for Faulty {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.appends.set(self.appends.get() + 1);
        match self.due() {
            Some(Fault::AppendFails) => {
                // The file takes a part of the line, as a failed append leaves it.
                self.file.append(&bytes[..bytes.len() / 2])?;
                Err(io::ErrorKind::StorageFull.into())
            }
            Some(Fault::AppendUnwinds) => panic!("the append unwinds"),
            _ => self.file.append(bytes),
        }
    }

    fn sync(&mut self) -> io::Result<()> {
        self.now.set(self.now.get() + self.sync_us.get());
        match self.due() {
            Some(Fault::SyncFails) => Err(io::ErrorKind::Other.into()),
            Some(Fault::SyncUnwinds) => panic!("the sync unwinds"),
            _ => self.file.sync(),
        }
    }
}

/// The world's call: each request takes the script's next answer, and an acknowledgment under [`OWN`] once
/// the script is spent. It runs the caller's hook behind the request's write, as the cell's connection does.
struct Scripted<'w>(&'w World);

impl Call for Scripted<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.called(request, &mut || {})
    }

    fn refused_as(&self) -> Option<&str> {
        Some("the double's status")
    }

    fn called(&mut self, request: Request, sent: &mut dyn FnMut()) -> Result<Reply, String> {
        let world = self.0;
        world.asked.borrow_mut().push(request);
        world.now.set(world.now.get() + CALL_US);
        let answer = world.answers.borrow_mut().pop_front();
        let answer = answer.unwrap_or(Answer::Acked);
        if let Answer::Unwritten(why) = answer {
            return Err(why.to_owned());
        }
        world.hooks.set(world.hooks.get() + 1);
        sent();
        let replied = |session, replied| Ok(Reply { session, replied });
        match answer {
            Answer::Acked => replied(OWN, Replied::Acked),
            Answer::Refused => replied(OWN, Replied::Refused),
            Answer::Under(session, under) => replied(session, under),
            Answer::Ended(why) | Answer::Unwritten(why) => Err(why.to_owned()),
            Answer::Unwinds => panic!("the call unwinds"),
        }
    }
}

/// The pattern of the scripted fills: eight keys of the gated shape's classes.
fn pattern() -> Acts {
    Acts::new(SEED, 8, shape().classes.clone(), &[3, 1]).unwrap()
}

fn given(instant: Option<Instant>) -> Given {
    Given {
        instant,
        ..Given::default()
    }
}

/// What a scripted fill is run under: its inputs and the instant its start was armed with.
#[derive(Clone, Copy, Default)]
struct Under {
    inputs: Inputs,
    instant: Option<Instant>,
}

/// `tried` runs `body` over the world's wrapper: the record is begun for the fill of run `RUN`, [`CYCLE`],
/// [`START`] and [`OWN`] behind one dial, and `body` is handed the call with the tries it enters its lines in.
fn tried<T>(
    world: &World,
    under: Under,
    body: impl FnOnce(Result<Tried<'_, Scripted<'_>>, String>, &Tries<'_>) -> T,
) -> T {
    let (clock, pause) = (|| world.clock(), |pace: Duration| world.pause(pace));
    let journal = |dir: &Path, name: &str| world.journal(dir, name);
    let boot = (!world.hostless.get()).then(|| "5f1c3b7e-0d0a-4b8e-9d55-3c1f2a6b7c8d".to_owned());
    let seams = Seams {
        clock: &clock,
        pause: &pause,
        journal: &journal,
        seen: Seen {
            host_time: boot.is_some(),
            boot,
        },
    };
    let tries = Tries::new(under.inputs, &given(under.instant), seams);
    let fill = Fill {
        run: RUN,
        cycle: CYCLE,
        start: START,
        session: Some(OWN),
        limit_s: 160,
    };
    let again: Dial<'_, Scripted<'_>> = Box::new(|| world.dial());
    let call = world
        .dial()
        .and_then(|call| tries.begun(world.dir(), &fill, pattern().acts(), (call, again)));
    body(call, &tries)
}

/// The cell's loop over `call`: the standing fill's acts and its line `FILLED`, over a blank book of the
/// world's directory. It returns the loop's result with the ledger's bytes.
fn looped(world: &World, call: &mut impl Call) -> (Result<(), String>, Vec<u8>) {
    let cover = Cover::new(RUN, CYCLE, SEED, 8);
    let mut book = Book::create(world.dir(), &cover).unwrap();
    let filled = filled_line(call, &mut book, OWN, &pattern(), &mut Vec::new());
    drop(book);
    (filled, std::fs::read(world.dir().join(LEDGER)).unwrap())
}

/// What a try's line states, less its readings: the place, the act, the try, the session, the outcome and
/// the text.
type Stated<'t> = (
    Option<u64>,
    (&'t str, u64, u64),
    u64,
    Option<u64>,
    &'t str,
    Option<&'t str>,
);

fn stated(entered: &Try) -> Stated<'_> {
    let act = (entered.op.as_str(), entered.key, entered.version);
    let (outcome, why) = (entered.outcome.as_str(), entered.why.as_deref());
    (
        entered.place,
        act,
        entered.attempt,
        entered.session,
        outcome,
        why,
    )
}

/// The lines a command printed, each with its tag, less the empty ones.
fn printed(out: &[u8]) -> Vec<String> {
    let text = std::str::from_utf8(out).unwrap();
    let lines = text.lines().filter(|line| !line.is_empty());
    lines.map(str::to_owned).collect()
}

/// The clock's reading at the first send of a scripted fill: the world's first reading and one dial.
const FIRST_SEND: u64 = 1_000_000 + DIAL_US;

/// A fill whose every act is acknowledged at once leaves the ledger that the cell's loop leaves
/// over the bare call, byte for byte, hands the channel the bare loop's requests, and enters one line an act:
/// `acked`, the first try, at the act's place, with the two readings around its call. A wrapper that sent an
/// act twice, entered a line beside the acts or kept a reply back is red here.
#[test]
fn a_fill_acknowledged_at_once_writes_the_ledger_of_the_bare_call_byte_for_byte_and_one_entry_an_act()
 {
    let bare = World::new(&[]);
    let (filled, ledger) = looped(&bare, &mut Scripted(&bare));
    assert_eq!(filled, Ok(()));
    let world = World::new(&[]);
    let (through, wrapped) = tried(&world, Under::default(), |call, _| {
        looped(&world, &mut call.unwrap())
    });
    assert_eq!(through, Ok(()));
    assert!(
        wrapped == ledger,
        "the ledger of the loop over the wrapper is the ledger over the bare call, byte for byte"
    );
    assert_eq!(
        *world.asked.borrow(),
        *bare.asked.borrow(),
        "one request an act, in the bare loop's order"
    );
    let (acts, tries) = (pattern().acts(), world.tries());
    let expected: Vec<Stated<'_>> = (0..)
        .zip(&acts)
        .map(|(place, act)| {
            let act = (act.op.word(), act.key, act.version);
            (Some(place), act, 1, Some(OWN), "acked", None)
        })
        .collect();
    assert_eq!(tries.iter().map(stated).collect::<Vec<_>>(), expected);
    for (at, entered) in (0..).zip(&tries) {
        let send = FIRST_SEND + at * CALL_US;
        let read = (entered.seq, entered.send_us, entered.reply_us);
        assert_eq!(read, (at, Some(send), Some(send + CALL_US)), "{entered:?}");
    }
    assert_eq!(
        (world.dials.get(), world.paused.borrow().len()),
        (1, 0),
        "one dial and no pause"
    );
    assert_eq!(
        world.reads.get(),
        2 * acts.len(),
        "two readings of the clock an act"
    );
}

/// A put refused three times and then acknowledged has three `refused` lines and one `acked`,
/// each the same request, one pause of the fill's own behind each refusal, and the ledger's one row an act: the
/// loop above saw one act and one acknowledgment. At the least bound the same script ends the fill at its
/// first refusal, since the pause alone passes that bound, and the ledger takes no row.
#[test]
fn a_put_refused_three_times_and_then_acknowledged_has_three_refused_lines_one_acked_and_one_row() {
    let script = [Answer::Refused, Answer::Refused, Answer::Refused];
    let bare = World::new(&[]);
    let (_, ledger) = looped(&bare, &mut Scripted(&bare));
    let world = World::new(&script);
    let (filled, wrapped) = tried(&world, Under::default(), |call, _| {
        looped(&world, &mut call.unwrap())
    });
    assert_eq!(filled, Ok(()));
    assert!(wrapped == ledger, "one row an act, as over the bare call");
    let (first, tries) = (pattern().acts()[0], world.tries());
    let act = (first.op.word(), first.key, first.version);
    let lines: Vec<Stated<'_>> = tries[..5].iter().map(stated).collect();
    let refused = |attempt| (Some(0), act, attempt, Some(OWN), "refused", None);
    assert_eq!(lines[..3], [refused(1), refused(2), refused(3)]);
    assert_eq!(lines[3], (Some(0), act, 4, Some(OWN), "acked", None));
    assert_eq!(
        (lines[4].0, lines[4].2),
        (Some(1), 1),
        "the next act is at the next place, at its first try"
    );
    let asked = world.asked.borrow();
    assert!(asked[..4].iter().all(|request| *request == asked[0]));
    assert_eq!(asked.len(), pattern().acts().len() + 3);
    let pause = Duration::from_millis(DEFAULT_PAUSE_MS);
    assert_eq!(*world.paused.borrow(), [pause; 3]);
    // Each try's send follows the reply ahead of it by the pause, and the line's sync took none of it.
    let cycle = CALL_US + DEFAULT_PAUSE_MS * 1000;
    for (at, entered) in (0..4).zip(&tries) {
        let send = FIRST_SEND + at * cycle;
        let read = (entered.send_us, entered.reply_us);
        assert_eq!(read, (Some(send), Some(send + CALL_US)), "{entered:?}");
    }

    let least = World::new(&script);
    let inputs = Inputs {
        bound_ms: 1,
        ..Inputs::default()
    };
    let under = Under {
        inputs,
        ..Under::default()
    };
    let (filled, _) = tried(&least, under, |call, _| looped(&least, &mut call.unwrap()));
    let refusal = filled.unwrap_err();
    assert!(
        refusal.contains("Refused as the double's status"),
        "{refusal}"
    );
    let tries = least.tries();
    assert_eq!(tries.iter().map(stated).collect::<Vec<_>>(), [refused(1)]);
    assert_eq!(
        (
            least.asked.borrow().len(),
            Book::open(least.dir(), &Cover::new(RUN, CYCLE, SEED, 8))
                .unwrap()
                .map(|(ledger, _)| ledger.lines.len())
        ),
        (1, Some(0)),
        "one request, and no row behind a refusal that went back"
    );
}

/// Under a bound of 1 ms and no pause, a put that is refused each time is sent ten times: each
/// reply up to the ninth is read inside the bound, so the request goes again, and the tenth reply is read at
/// the bound, which ends the fill with that refusal. Each of the ten tries is entered, and nothing is sent
/// behind the tenth. A wrapper that read the bound as passed one reading early sends nine; one that took a
/// reading at the bound as inside it sends eleven.
#[test]
fn a_put_refused_past_the_bound_ends_the_fill_by_the_clock_with_each_try_entered_and_nothing_behind()
 {
    let world = World::new(&vec![Answer::Refused; 32]);
    let inputs = Inputs {
        bound_ms: 1,
        pause_ms: 0,
    };
    let under = Under {
        inputs,
        ..Under::default()
    };
    let (filled, _) = tried(&world, under, |call, _| looped(&world, &mut call.unwrap()));
    assert!(filled.is_err_and(|why| why.contains("Refused")));
    let tries = world.tries();
    assert_eq!(tries.len(), 10, "{tries:?}");
    for (at, entered) in (0..).zip(&tries) {
        let send = FIRST_SEND + at * CALL_US;
        assert_eq!(
            (entered.attempt, entered.outcome.as_str()),
            (at + 1, "refused")
        );
        let read = (entered.send_us, entered.reply_us);
        assert_eq!(read, (Some(send), Some(send + CALL_US)), "{entered:?}");
    }
    assert_eq!(
        tries[8].reply_us.map(|reply| reply - FIRST_SEND),
        Some(900),
        "the ninth reply lies inside the bound of 1000 us, so the request went a tenth time"
    );
    assert_eq!(
        tries[9].reply_us.map(|reply| reply - FIRST_SEND),
        Some(1000),
        "the tenth reply lies the bound behind the first send"
    );
    assert_eq!(world.asked.borrow().len(), 10, "nothing is sent behind it");
    assert!(world.paused.borrow().is_empty(), "a pause of 0 sleeps none");
}

/// The request of `act` as the cell's loop asks it.
fn request(act: Act) -> Request {
    Request {
        op: act.op,
        key: act.key,
        version: act.version,
        class: pattern().class(act.key),
    }
}

/// The text of the world's record.
fn text(world: &World) -> String {
    std::fs::read_to_string(world.dir().join(NAME)).unwrap()
}

/// The record's text, every member written out by hand: the header with the fill's bound, pause,
/// boot id and `host_time`, and one line a try. A member with no value is `null`: the place of a put outside
/// the pattern's order, the session and no text beside no reply, no text beside a reply. The reader returns
/// each written line, refuses a line with a member outside the two forms and a line that is an array, and
/// tells a cut last line from a whole one.
#[test]
fn the_record_s_text_holds_null_for_each_absent_value_and_its_reader_returns_each_line_as_written()
{
    let world = World::new(&[
        Answer::Acked,
        Answer::Refused,
        Answer::Acked,
        Answer::Ended("the channel ended"),
    ]);
    let acts = pattern().acts();
    tried(&world, Under::default(), |call, _| {
        let mut call = call.unwrap();
        for act in &acts[..3] {
            assert_eq!(call.call(request(*act)).unwrap().replied, Replied::Acked);
        }
        // Two puts outside the pattern's order, as a stream's refill is: the pattern's next act is another.
        let refill = call.call(request(acts[0])).unwrap();
        let apart = call.call(invalidate(5, 9)).unwrap();
        assert_eq!(
            (refill.replied, apart.replied),
            (Replied::Acked, Replied::Acked)
        );
    });
    let header = r#"{"form":1,"run":"simulated","cycle":1,"start":2,"session":30064771074,"bound_ms":1000,"pause_ms":10,"limit_s":160,"boot_id":"5f1c3b7e-0d0a-4b8e-9d55-3c1f2a6b7c8d","host_time":true}"#;
    let tries = r#"
{"seq":0,"place":0,"op":"fill","key":0,"version":1,"try":1,"session":30064771074,"outcome":"acked","why":null,"send_us":1000040,"reply_us":1000140}
{"seq":1,"place":1,"op":"fill","key":1,"version":1,"try":1,"session":30064771074,"outcome":"refused","why":null,"send_us":1000140,"reply_us":1000240}
{"seq":2,"place":1,"op":"fill","key":1,"version":1,"try":2,"session":30064771074,"outcome":"acked","why":null,"send_us":1010240,"reply_us":1010340}
{"seq":3,"place":2,"op":"fill","key":2,"version":1,"try":1,"session":null,"outcome":"none","why":"the channel ended","send_us":1010340,"reply_us":1010440}
{"seq":4,"place":2,"op":"fill","key":2,"version":1,"try":2,"session":30064771074,"outcome":"acked","why":null,"send_us":1020480,"reply_us":1020580}
{"seq":5,"place":null,"op":"fill","key":0,"version":1,"try":1,"session":30064771074,"outcome":"acked","why":null,"send_us":1020580,"reply_us":1020680}
{"seq":6,"place":null,"op":"invalidate","key":5,"version":9,"try":1,"session":30064771074,"outcome":"acked","why":null,"send_us":1020680,"reply_us":1020780}
"#;
    let written = text(&world);
    assert_eq!(written, format!("{header}{tries}"));
    let read = world.read();
    let lines: Vec<String> = (read.parts[0].tries.iter())
        .map(|entered| serde_json::to_string(entered).unwrap())
        .collect();
    let by_hand: Vec<&str> = tries.lines().skip(1).collect();
    assert_eq!(lines, by_hand, "each written line is read back");
    assert_eq!(
        serde_json::to_string(&read.parts[0].header).unwrap(),
        header
    );
    assert_eq!(
        (read.parts.len(), read.cut, read.parts[0].cut, read.bytes),
        (1, false, false, written.len())
    );

    let path = world.dir().join(NAME);
    let with = |more: &str| {
        std::fs::write(&path, format!("{written}{more}")).unwrap();
        read_within(world.dir(), RECORD_LIMIT).map(|read| read.expect("the record"))
    };
    let cut = with(r#"{"seq":7,"place":null,"op":"fi"#).unwrap();
    assert_eq!(
        (cut.cut, cut.parts[0].cut, cut.parts[0].tries.len()),
        (true, true, 7),
        "bytes with no line feed are the cut line, and the whole lines stand"
    );
    let whole = with("").unwrap();
    assert!(!whole.cut && !whole.parts[0].cut);
    let refused = format!("{NAME}: line 9 is no line of the record");
    let more = r#"{"seq":7,"place":null,"op":"fill","key":0,"version":1,"try":1,"session":30064771074,"outcome":"acked","why":null,"send_us":1,"reply_us":2,"status":3}"#;
    let unknown = with(&format!("{more}\n")).unwrap_err();
    assert_eq!(unknown, refused, "a member outside the try's");
    let more = header.replace("\"host_time\":true", "\"host_time\":true,\"offset_us\":0");
    let unknown = with(&format!("{more}\n")).unwrap_err();
    assert_eq!(unknown, refused, "a member outside the header's");
    let array = r#"[7,null,"fill",0,1,1,77,"acked",null,1,2]"#;
    let unkeyed = with(&format!("{array}\n")).unwrap_err();
    assert_eq!(unkeyed, refused, "an array of a try's values");
    let known = more_known();
    assert!(
        with(&format!("{known}\n")).is_ok(),
        "control: the same line less the member"
    );

    // Other inputs and a host that shows no boot id and another time namespace stand in the header.
    let other = World::new(&[]);
    other.hostless.set(true);
    let inputs = Inputs {
        bound_ms: 250,
        pause_ms: 7,
    };
    let under = Under {
        inputs,
        ..Under::default()
    };
    tried(&other, under, |call, _| {
        call.unwrap().call(request(acts[0])).unwrap();
    });
    let stated = r#"{"form":1,"run":"simulated","cycle":1,"start":2,"session":30064771074,"bound_ms":250,"pause_ms":7,"limit_s":160,"boot_id":null,"host_time":false}"#;
    assert_eq!(text(&other).lines().next(), Some(stated));
}

/// A whole try's line of the members the reader knows.
fn more_known() -> &'static str {
    r#"{"seq":7,"place":null,"op":"fill","key":0,"version":1,"try":1,"session":30064771074,"outcome":"acked","why":null,"send_us":1,"reply_us":2}"#
}

/// A channel error inside the bound: the try is entered with no reply and the channel's text,
/// the wrapper pauses, dials anew and sends the same request. A dial that fails is a try of its own that sent
/// nothing, entered with the dial's text and the readings around the dial. The text of another run or cycle
/// goes back at once with its line: no pause, no dial and no second send.
#[test]
fn a_channel_error_inside_the_bound_is_dialled_again_and_another_run_or_cycle_ends_the_act_at_once()
{
    let ended = "the channel ended";
    let world = World::new(&[Answer::Ended(ended)]);
    let refused = "the owner's socket: PermissionDenied";
    *world.dialled.borrow_mut() = VecDeque::from([Ok(()), Err(refused), Ok(())]);
    let (filled, _) = tried(&world, Under::default(), |call, _| {
        looped(&world, &mut call.unwrap())
    });
    assert_eq!(filled, Ok(()));
    let (first, tries) = (pattern().acts()[0], world.tries());
    let act = (first.op.word(), first.key, first.version);
    let lines: Vec<Stated<'_>> = tries[..3].iter().map(stated).collect();
    assert_eq!(
        lines,
        [
            (Some(0), act, 1, None, "none", Some(ended)),
            (Some(0), act, 2, None, "none", Some(refused)),
            (Some(0), act, 3, Some(OWN), "acked", None),
        ]
    );
    let pause = DEFAULT_PAUSE_MS * 1000;
    let second = FIRST_SEND + CALL_US + pause;
    let third = second + DIAL_US + pause + DIAL_US;
    let readings: Vec<_> = (tries[..3].iter())
        .map(|entered| (entered.send_us, entered.reply_us))
        .collect();
    assert_eq!(
        readings,
        [
            (Some(FIRST_SEND), Some(FIRST_SEND + CALL_US)),
            (Some(second), Some(second + DIAL_US)),
            (Some(third), Some(third + CALL_US)),
        ],
        "the failed dial's two readings stand around the dial, and the dial that connected lies ahead of \
         the third try's send reading"
    );
    let asked = world.asked.borrow();
    assert_eq!(asked[0], asked[1], "the same request");
    assert_eq!(
        (world.dials.get(), asked.len()),
        (3, pattern().acts().len() + 1),
        "the fill's dial and two more, and the failed dial sent nothing"
    );

    let world = World::new(&[Answer::Ended(ANOTHER)]);
    let (filled, _) = tried(&world, Under::default(), |call, _| {
        looped(&world, &mut call.unwrap())
    });
    assert_eq!(filled, Err(ANOTHER.to_owned()));
    let tries = world.tries();
    assert_eq!(
        tries.iter().map(stated).collect::<Vec<_>>(),
        [(Some(0), act, 1, None, "none", Some(ANOTHER))]
    );
    assert_eq!(
        (
            world.dials.get(),
            world.asked.borrow().len(),
            world.paused.borrow().len()
        ),
        (1, 1, 0),
        "no dial, no second send and no pause behind the text of another run or cycle"
    );
}

/// The lines that the calling thread told the error stream inside `body`, with what `body` returned.
fn told_in<T>(body: impl FnOnce() -> T) -> (T, Vec<String>) {
    let held = Deferred::begin();
    let ran = body();
    let told = waiting();
    drop(held);
    (ran, told)
}

/// A header of a fill of `run` and `cycle`, as another fill than the world's left it.
fn standing(run: &str, cycle: u64) -> String {
    line(&Header {
        form: 1,
        run: run.to_owned(),
        cycle,
        start: 1,
        session: Some(5),
        bound_ms: DEFAULT_BOUND_MS,
        pause_ms: DEFAULT_PAUSE_MS,
        limit_s: 160,
        boot_id: None,
        host_time: true,
    })
}

/// A record that stands from another run, or from another cycle, ends the fill ahead of any
/// send and stays as it stood. One of the same run and cycle takes a further header: its lines stay, and the
/// second fill's `place` and `seq` count from 0 behind its own header. A record whose last line was cut is
/// closed with a line feed ahead of that header, and the reader tells the cut end of the first fill.
#[test]
fn a_standing_record_of_another_run_or_cycle_is_refused_ahead_of_any_send_and_its_own_takes_a_header()
 {
    for (run, cycle) in [("another", CYCLE), (RUN, CYCLE + 1)] {
        let world = World::new(&[]);
        let stood = standing(run, cycle);
        std::fs::write(world.dir().join(NAME), &stood).unwrap();
        let refused = tried(&world, Under::default(), |call, _| call.err());
        let another = format!("{NAME} stands from another run or cycle");
        assert_eq!(refused, Some(another), "{run} {cycle}");
        assert_eq!(
            (world.asked.borrow().len(), text(&world)),
            (0, stood),
            "no request, and the record as it stood"
        );
    }
    // A standing record that the reader refuses names no run and no cycle to hold the fill to.
    let unformed = format!("{}{{\"more\":1}}\n{}\n", standing(RUN, CYCLE), more_known());
    for (stood, line) in [("{\"seq\":0}\n".to_owned(), 1), (unformed, 2)] {
        let world = World::new(&[]);
        std::fs::write(world.dir().join(NAME), &stood).unwrap();
        let refused = tried(&world, Under::default(), |call, _| call.err());
        let no_line = format!("{NAME}: line {line} is no line of the record");
        assert_eq!(refused, Some(no_line));
        assert_eq!((world.asked.borrow().len(), text(&world)), (0, stood));
    }
    let world = World::new(&[Answer::Refused]);
    let acts = pattern().acts();
    tried(&world, Under::default(), |call, _| {
        let mut call = call.unwrap();
        for act in &acts[..2] {
            call.call(request(*act)).unwrap();
        }
    });
    let first = text(&world);
    let inputs = Inputs {
        bound_ms: 500,
        pause_ms: 0,
    };
    let under = Under {
        inputs,
        ..Under::default()
    };
    tried(&world, under, |call, _| {
        let mut call = call.unwrap();
        for act in &acts[..2] {
            call.call(request(*act)).unwrap();
        }
    });
    assert!(
        text(&world).starts_with(&first),
        "the first fill's lines stay"
    );
    let read = world.read();
    let counted: Vec<Vec<(u64, Option<u64>, u64)>> = (read.parts.iter())
        .map(|part| {
            let lines = part.tries.iter();
            lines
                .map(|entered| (entered.seq, entered.place, entered.attempt))
                .collect()
        })
        .collect();
    assert_eq!(
        counted,
        [
            vec![(0, Some(0), 1), (1, Some(0), 2), (2, Some(1), 1)],
            vec![(0, Some(0), 1), (1, Some(1), 1)]
        ]
    );
    let bounds: Vec<_> = (read.parts.iter())
        .map(|part| (part.header.bound_ms, part.header.pause_ms))
        .collect();
    assert_eq!(bounds, [(1000, 10), (500, 0)]);

    // The first fill's last line cut: the part of a line with no line feed.
    let world = World::new(&[]);
    let cut = format!(
        "{}{}\n{}",
        standing(RUN, CYCLE),
        more_known(),
        r#"{"seq":8,"pla"#
    );
    std::fs::write(world.dir().join(NAME), &cut).unwrap();
    tried(&world, Under::default(), |call, _| {
        call.unwrap().call(request(acts[0])).unwrap();
    });
    assert!(text(&world).starts_with(&format!("{cut}\n{{\"form\":1,")));
    let read = world.read();
    let parts: Vec<_> = (read.parts.iter())
        .map(|part| (part.tries.len(), part.cut))
        .collect();
    assert_eq!(
        (parts, read.cut),
        (vec![(1, true), (1, false)], false),
        "the cut end of the first fill, and the second fill whole"
    );
}

/// A line that is not appended and synced, by a failure or by an unwind of the journal, latches
/// the record: the reply of that try goes back as it stands, so the acknowledged act keeps its row, no later
/// request is sent, the loop ends with the cause, and the case ends at 1. The file holds the line whole behind
/// a sync that failed and in part behind an append that did. A header that is not written ends the fill ahead
/// of any send.
#[test]
fn a_line_that_cannot_be_appended_or_synced_sends_no_later_request_and_ends_the_case_at_1() {
    let faults = [
        (Fault::SyncFails, "Other", 2, false),
        (Fault::SyncUnwinds, "its journal unwound", 2, false),
        (Fault::AppendFails, "StorageFull", 1, true),
        (Fault::AppendUnwinds, "its journal unwound", 1, false),
    ];
    for (fault, cause, whole, cut) in faults {
        let world = World::new(&[]);
        // The header is the first append, and the second act's line the third.
        world.fault.set(Some((3, fault)));
        let ((filled, exit), told) = told_in(|| {
            tried(&world, Under::default(), |call, tries| {
                let (filled, _) = looped(&world, &mut call.unwrap());
                (filled, tries.printed(0, &mut Vec::new()))
            })
        });
        let latched = format!("{NAME}: {cause}; the fill sends no later request");
        assert_eq!(filled, Err(latched.clone()), "{fault:?}");
        assert_eq!(
            world.asked.borrow().len(),
            2,
            "{fault:?}: the act whose line failed is the last request"
        );
        let cover = Cover::new(RUN, CYCLE, SEED, 8);
        let rows = Book::open(world.dir(), &cover).unwrap();
        assert_eq!(
            rows.map(|(ledger, _)| ledger.lines.len()),
            Some(2),
            "{fault:?}: the acknowledgment whose line failed keeps its row"
        );
        assert_eq!(exit, 1, "{fault:?}: a fill that ended at 0 ends at 1");
        assert!(
            told.contains(&format!("cell: {latched}")),
            "{fault:?}: {told:?}"
        );
        let read = world.read();
        assert_eq!(
            (read.parts[0].tries.len(), read.cut),
            (whole, cut),
            "{fault:?}"
        );
    }
    for (fault, cause) in [
        (Fault::SyncFails, "Other"),
        (Fault::AppendUnwinds, "its journal unwound"),
    ] {
        let world = World::new(&[]);
        world.fault.set(Some((1, fault)));
        let first = request(pattern().acts()[0]);
        let refused = tried(&world, Under::default(), |call, tries| {
            let refused = call.unwrap().call(first);
            (refused, tries.printed(0, &mut Vec::new()))
        });
        let latched = format!("{NAME}: {cause}; the fill sends no later request");
        assert_eq!(refused, (Err(latched), 1), "{fault:?}");
        assert_eq!(world.asked.borrow().len(), 0, "{fault:?}: no send");
    }
}

/// The connect writes nothing. The record is created at the fill's first put, behind the standing fill's two
/// looks at the directory's room, so it takes no entry that those looks count: a fill that connected and
/// handed down no put leaves no record and prints no line. At the first put the header stands, alone, when
/// the request is written.
#[test]
fn the_connect_creates_no_record_and_the_first_put_writes_the_header_ahead_of_its_send() {
    let first = request(pattern().acts()[0]);
    let world = World::new(&[]);
    let (exit, printed) = tried(&world, Under::default(), |call, tries| {
        let mut call = call.unwrap();
        assert!(
            !world.dir().join(NAME).exists(),
            "no entry behind the connect"
        );
        call.call(get(3, 0)).unwrap();
        assert!(!world.dir().join(NAME).exists(), "none behind a get");
        drop(call);
        let mut out = Vec::new();
        (tries.printed(0, &mut out), out.len())
    });
    assert_eq!(
        (exit, printed, world.dir().join(NAME).exists()),
        (0, 0, false)
    );

    let world = World::new(&[]);
    tried(&world, Under::default(), |call, _| {
        let mut stood = None;
        let written = &mut || stood = Some(text(&world).lines().count());
        call.unwrap().called(first, written).unwrap();
        assert_eq!(stood, Some(1), "the header alone, at the request's write");
    });
    assert_eq!(text(&world).lines().count(), 2);
}

/// The two inputs: 1000 ms and 10 ms where unset or empty, each limit taken, and another word
/// refused with the variable's name and the values it admits. Each variable is looked up once.
#[test]
fn the_fill_s_inputs_take_their_defaults_hold_their_limits_and_refuse_another_word() {
    let lookups = Cell::new(0);
    let read = |bound: Option<&str>, pause: Option<&str>| {
        Inputs::read(&|name: &str| {
            lookups.set(lookups.get() + 1);
            match name {
                "KESTRIKE_CELL_FILL_BOUND_MS" => bound.map(OsString::from),
                "KESTRIKE_CELL_FILL_PAUSE_MS" => pause.map(OsString::from),
                _ => None,
            }
        })
    };
    let of = |bound_ms, pause_ms| Ok(Inputs { bound_ms, pause_ms });
    assert_eq!(read(None, None), of(1000, 10));
    assert_eq!(lookups.get(), 2, "one lookup a variable");
    assert_eq!(read(Some(""), Some("")), of(1000, 10));
    assert_eq!(
        Inputs::default(),
        Inputs {
            bound_ms: 1000,
            pause_ms: 10
        }
    );
    assert_eq!(read(Some("1"), Some("0")), of(1, 0));
    assert_eq!(read(Some("600000"), Some("1000")), of(600_000, 1000));
    assert_eq!((MAX_BOUND_MS, MAX_PAUSE_MS), (600_000, 1000));
    let bound = "KESTRIKE_CELL_FILL_BOUND_MS: it admits a whole number of 1 to 600000";
    for word in [
        "0",
        "600001",
        "ten",
        "-1",
        " 5",
        "1.5",
        "18446744073709551616",
    ] {
        assert_eq!(read(Some(word), None), Err(bound.to_owned()), "{word}");
    }
    let pause = "KESTRIKE_CELL_FILL_PAUSE_MS: it admits a whole number of 0 to 1000";
    for word in ["1001", "soon", "-0", "1e2"] {
        assert_eq!(read(None, Some(word)), Err(pause.to_owned()), "{word}");
    }
    // The command refuses the word at 2 ahead of the fill: nothing of the state directory is read or written.
    let cycle = Cycle::new();
    let entries = || std::fs::read_dir(cycle.dir()).unwrap().count();
    let stood = entries();
    let var = |name: &str| (name == "KESTRIKE_CELL_FILL_PAUSE_MS").then(|| OsString::from("1001"));
    let (exit, told) =
        told_in(|| super::crash::fill_in(&var, cycle.exercise.clone(), own_euid().into()));
    assert_eq!((exit, entries()), (2, stood));
    assert!(
        told.first()
            .is_some_and(|line| line.starts_with(&format!("cell: {pause}"))),
        "{told:?}"
    );
}

/// The caller's hook runs at the first try that wrote its request whole and at no later one; a get passes
/// through with no line and is sent once, whatever comes back; and the refusal's status is the wrapped
/// call's. The first try here ends ahead of its request's write, the second is refused behind a whole write
/// and the third is acknowledged: the hook runs once, at the second.
#[test]
fn the_hook_runs_at_the_first_whole_write_alone_a_get_has_no_line_and_the_status_is_the_wrapped_call_s()
 {
    let unwritten = "the channel: BrokenPipe";
    let world = World::new(&[
        Answer::Unwritten(unwritten),
        Answer::Refused,
        Answer::Acked,
        Answer::Under(OWN, Replied::Miss),
        Answer::Ended("the channel ended"),
    ]);
    let first = pattern().acts()[0];
    tried(&world, Under::default(), |call, _| {
        let mut call = call.unwrap();
        let mut ran = Vec::new();
        let reply = call.called(request(first), &mut || ran.push(world.asked.borrow().len()));
        assert_eq!(reply.map(|reply| reply.replied), Ok(Replied::Acked));
        assert_eq!(
            ran,
            [2],
            "once, at the second request, which was the first written whole"
        );
        assert_eq!(call.refused_as(), Some("the double's status"));
        let miss = call.call(get(3, 0));
        assert_eq!(miss.map(|reply| reply.replied), Ok(Replied::Miss));
        let ended = call.call(get(3, 0));
        assert_eq!(ended, Err("the channel ended".to_owned()));
    });
    assert_eq!(
        (world.asked.borrow().len(), world.dials.get()),
        (5, 2),
        "three tries of the put and each get once: an error of a get is not dialled again"
    );
    let tries = world.tries();
    let act = (first.op.word(), first.key, first.version);
    assert_eq!(
        tries.iter().map(stated).collect::<Vec<_>>(),
        [
            (Some(0), act, 1, None, "none", Some(unwritten)),
            (Some(0), act, 2, Some(OWN), "refused", None),
            (Some(0), act, 3, Some(OWN), "acked", None),
        ],
        "no line of a get"
    );
}

/// A reply that is neither an acknowledgment nor a refusal is entered `error`, the cell's fold of it for a
/// put, and sent again. A reply under another session than the header's is entered with its own session and
/// goes back at once, an acknowledgment for the loop to refuse and a refusal unsent again: nothing follows
/// the answer of a tenure that is not the open record's.
#[test]
fn another_reply_is_entered_as_the_cell_folds_it_and_one_under_another_session_goes_back_at_once() {
    let world = World::new(&[
        Answer::Under(OWN, Replied::Error),
        Answer::Under(OWN, Replied::Miss),
    ]);
    let (filled, _) = tried(&world, Under::default(), |call, _| {
        looped(&world, &mut call.unwrap())
    });
    assert_eq!(filled, Ok(()));
    let tries = world.tries();
    let outcomes: Vec<_> = (tries[..3].iter())
        .map(|entered| (entered.attempt, entered.outcome.as_str(), entered.session))
        .collect();
    let folded = [
        (1, "error", Some(OWN)),
        (2, "error", Some(OWN)),
        (3, "acked", Some(OWN)),
    ];
    assert_eq!(outcomes, folded);

    for foreign in [Replied::Acked, Replied::Refused] {
        let world = World::new(&[Answer::Under(OWN + 1, foreign.clone())]);
        let (filled, _) = tried(&world, Under::default(), |call, _| {
            looped(&world, &mut call.unwrap())
        });
        assert!(filled.is_err(), "{foreign:?}: the loop refuses it");
        let tries = world.tries();
        let entered: Vec<_> = (tries.iter())
            .map(|entered| (entered.attempt, entered.session))
            .collect();
        assert_eq!(entered, [(1, Some(OWN + 1))], "{foreign:?}");
        assert_eq!(
            (world.asked.borrow().len(), world.paused.borrow().len()),
            (1, 0),
            "{foreign:?}: one request and no pause"
        );
    }
}

/// `unwound` runs `body` and returns the message it unwound with.
fn unwound(body: impl FnOnce()) -> String {
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    let payload = caught.expect_err("the body unwinds");
    payload.downcast_ref::<&str>().map_or_else(
        || {
            payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default()
        },
        |text| (*text).to_owned(),
    )
}

/// A try whose call, dial or reply reading unwinds is entered with what was known at the unwind, and the
/// unwind goes on: the send reading with no reply where the call unwound, the reading ahead of the dial where
/// the dial did, and the outcome that came back with no reply reading where the clock did.
#[test]
fn a_try_whose_call_dial_or_reply_reading_unwinds_is_entered_with_what_was_known() {
    let first = pattern().acts()[0];
    let act = (first.op.word(), first.key, first.version);

    let world = World::new(&[Answer::Unwinds]);
    let message = unwound(|| {
        tried(&world, Under::default(), |call, _| {
            let _ = call.unwrap().call(request(first));
        });
    });
    assert_eq!(message, "the call unwinds");
    let tries = world.tries();
    assert_eq!(
        tries.iter().map(stated).collect::<Vec<_>>(),
        [(Some(0), act, 1, None, "none", Some(UNWOUND))]
    );
    assert_eq!(
        (tries[0].send_us, tries[0].reply_us),
        (Some(FIRST_SEND), None)
    );

    let world = World::new(&[Answer::Ended("the channel ended")]);
    *world.dialled.borrow_mut() = VecDeque::from([Ok(()), Err("unwinds")]);
    let message = unwound(|| {
        tried(&world, Under::default(), |call, _| {
            let _ = call.unwrap().call(request(first));
        });
    });
    assert_eq!(message, "the dial unwinds");
    let tries = world.tries();
    assert_eq!(
        stated(&tries[1]),
        (Some(0), act, 2, None, "none", Some(UNWOUND))
    );
    let dial = FIRST_SEND + CALL_US + DEFAULT_PAUSE_MS * 1000;
    assert_eq!((tries[1].send_us, tries[1].reply_us), (Some(dial), None));
    assert_eq!(
        world.asked.borrow().len(),
        1,
        "the try that unwound in its dial sent nothing"
    );

    let world = World::new(&[Answer::Refused]);
    // The first reading is the send's, and the second, behind the reply, unwinds.
    world.odd.borrow_mut().insert(1, Odd::Unwinds);
    let message = unwound(|| {
        tried(&world, Under::default(), |call, _| {
            let _ = call.unwrap().call(request(first));
        });
    });
    assert_eq!(message, "the clock unwinds");
    let tries = world.tries();
    assert_eq!(
        tries.iter().map(stated).collect::<Vec<_>>(),
        [(Some(0), act, 1, Some(OWN), "refused", None)],
        "the outcome that came back"
    );
    assert_eq!(
        (tries[0].send_us, tries[0].reply_us),
        (Some(FIRST_SEND), None)
    );
}

/// A clock that gives no reading, or one that goes back. At the first reading the request is still sent once,
/// its line holds `null` for that reading, and the refusal goes back as it stands. At a later reading, the
/// reply's, the one behind the line's sync or the next send's, nothing more is sent. A reply reading ahead of
/// the first send is entered as read and ends the act the same way: it gives no time.
#[test]
fn an_absent_reading_or_one_that_went_back_is_entered_as_read_and_ends_the_act_s_resends() {
    type Readings = (Option<u64>, Option<u64>);
    let first = pattern().acts()[0];
    // Each row: the reading that is odd, the requests sent, and the readings of the last line.
    let rows: [(usize, Odd, usize, Readings); 5] = [
        (0, Odd::Absent, 1, (None, Some(FIRST_SEND + CALL_US))),
        (1, Odd::Absent, 1, (Some(FIRST_SEND), None)),
        (
            2,
            Odd::Absent,
            1,
            (Some(FIRST_SEND), Some(FIRST_SEND + CALL_US)),
        ),
        (
            3,
            Odd::Absent,
            1,
            (Some(FIRST_SEND), Some(FIRST_SEND + CALL_US)),
        ),
        (
            1,
            Odd::Back(CALL_US + 1),
            1,
            (Some(FIRST_SEND), Some(FIRST_SEND - 1)),
        ),
    ];
    for (at, odd, sent, readings) in rows {
        let world = World::new(&[Answer::Refused, Answer::Refused]);
        world.odd.borrow_mut().insert(at, odd);
        let reply = tried(&world, Under::default(), |call, _| {
            call.unwrap().call(request(first))
        });
        assert_eq!(
            reply.map(|reply| reply.replied),
            Ok(Replied::Refused),
            "reading {at}: the refusal goes back as it stands"
        );
        assert_eq!(world.asked.borrow().len(), sent, "reading {at} {odd:?}");
        let tries = world.tries();
        let last = tries.last().unwrap();
        assert_eq!(
            tries.len(),
            sent,
            "reading {at} {odd:?}: one line a request"
        );
        assert_eq!(
            (last.send_us, last.reply_us),
            readings,
            "reading {at} {odd:?}"
        );
    }
    // Control: with every reading plain the same script sends the request again.
    let world = World::new(&[Answer::Refused, Answer::Refused]);
    tried(&world, Under::default(), |call, _| {
        call.unwrap().call(request(first)).unwrap();
    });
    assert_eq!(world.asked.borrow().len(), 3);
}

/// The bound is held at the reading ahead of each later send, so a bound that passes inside the line's sync,
/// inside the pause or inside the dial sends nothing more, and the last reply or error goes back as it
/// stands. A try that dialled and sent nothing has no line; a dial that fails past the bound is a try with
/// its line. The pause runs from the try's end: a sync that took a part of it leaves the rest to sleep, and
/// one that outlasted it leaves none, so the next send follows the sync.
#[test]
fn a_bound_that_passes_inside_the_sync_the_pause_or_the_dial_sends_nothing_more() {
    let first = pattern().acts()[0];
    let under = |bound_ms, pause_ms| Under {
        inputs: Inputs { bound_ms, pause_ms },
        ..Under::default()
    };
    let refused = [Answer::Refused, Answer::Refused];

    // Inside the sync: the reply is read inside the bound of 1 ms, and the line's sync takes 2 ms.
    let world = World::new(&refused);
    world.sync_us.set(2_000);
    let reply = tried(&world, under(1, 0), |call, _| {
        call.unwrap().call(request(first))
    });
    assert_eq!(reply.map(|reply| reply.replied), Ok(Replied::Refused));
    assert_eq!((world.asked.borrow().len(), world.tries().len()), (1, 1));
    let control = World::new(&refused);
    tried(&control, under(1, 0), |call, _| {
        call.unwrap().call(request(first)).unwrap();
    });
    assert_eq!(
        control.asked.borrow().len(),
        3,
        "control: a sync that takes no time"
    );

    // Inside the pause: a bound of 5 ms under a pause of 10 ms.
    let world = World::new(&refused);
    let reply = tried(&world, under(5, 10), |call, _| {
        call.unwrap().call(request(first))
    });
    assert_eq!(reply.map(|reply| reply.replied), Ok(Replied::Refused));
    assert_eq!((world.asked.borrow().len(), world.tries().len()), (1, 1));
    assert_eq!(*world.paused.borrow(), [Duration::from_millis(10)]);

    // Inside the dial: the error is read inside the bound of 5 ms, and the dial behind it takes 6 ms.
    let ended = "the channel ended";
    for failing in [false, true] {
        let world = World::new(&[Answer::Ended(ended)]);
        let limit = "the owner did not answer inside the limit";
        let dials = [Ok(()), if failing { Err(limit) } else { Ok(()) }];
        *world.dialled.borrow_mut() = VecDeque::from(dials);
        let reply = tried(&world, under(5, 0), |call, _| {
            world.dial_us.set(6_000);
            call.unwrap().call(request(first))
        });
        let (back, lines) = if failing { (limit, 2) } else { (ended, 1) };
        assert_eq!(reply, Err(back.to_owned()), "{failing}");
        assert_eq!(
            (
                world.asked.borrow().len(),
                world.dials.get(),
                world.tries().len()
            ),
            (1, 2, lines),
            "{failing}: one request, and a line of the dial only where it failed"
        );
    }

    // The pause and the sync: each row is the sync's time, what is slept, and the second try's send reading
    // behind the first reply.
    for (sync_us, slept, behind) in [
        (0, Some(10_000), 10_000),
        (4_000, Some(6_000), 10_000),
        (15_000, None, 15_000),
    ] {
        let world = World::new(&[Answer::Refused]);
        tried(&world, Under::default(), |call, _| {
            world.sync_us.set(sync_us);
            call.unwrap().call(request(first)).unwrap();
        });
        let paused: Vec<u64> = (world.paused.borrow().iter())
            .map(|pace| pace.as_micros() as u64)
            .collect();
        assert_eq!(paused, Vec::from_iter(slept), "a sync of {sync_us} us");
        let tries = world.tries();
        let reply = tries[0].reply_us.unwrap();
        assert_eq!(
            tries[1].send_us,
            Some(reply + behind),
            "a sync of {sync_us} us"
        );
    }
}

/// Beside an instant that the fill serves, a held instant of a write, a point or `streaming`, an error of a
/// call is entered and handed back at once: no pause, no dial, the channel's own text, by which the fill
/// reads the cut. A `refused` reply is sent again there as everywhere. Beside an instant of the pass, beside
/// `late` and with none the error is dialled again.
#[test]
fn beside_an_instant_that_the_fill_serves_an_error_goes_back_at_once_and_a_refusal_is_sent_again() {
    let ended = "the channel ended";
    let first = pattern().acts()[0];
    let served = [
        Instant::PayloadWrite,
        Instant::SuffixWrite,
        Instant::Point(State::POINTS[0]),
        Instant::Streaming,
    ];
    for instant in served {
        let under = Under {
            instant: Some(instant),
            ..Under::default()
        };
        let world = World::new(&[Answer::Refused, Answer::Acked, Answer::Ended(ended)]);
        let (filled, _) = tried(&world, under, |call, _| looped(&world, &mut call.unwrap()));
        let word = instant.word();
        assert_eq!(
            filled,
            Err(ended.to_owned()),
            "{word}: the channel's own text"
        );
        let tries = world.tries();
        let entered: Vec<_> = (tries.iter())
            .map(|entered| (entered.place, entered.attempt, entered.outcome.as_str()))
            .collect();
        assert_eq!(
            entered,
            [
                (Some(0), 1, "refused"),
                (Some(0), 2, "acked"),
                (Some(1), 1, "none")
            ],
            "{word}"
        );
        assert_eq!(tries[2].why.as_deref(), Some(ended), "{word}");
        assert_eq!(
            (
                world.dials.get(),
                world.asked.borrow().len(),
                world.paused.borrow().len()
            ),
            (1, 3, 1),
            "{word}: one dial, and the one pause behind the refusal"
        );
    }
    let unserved = [
        None,
        Some(Instant::Pass(Stage::WalkDone)),
        Some(Instant::Late),
    ];
    for instant in unserved {
        let under = Under {
            instant,
            ..Under::default()
        };
        let world = World::new(&[Answer::Ended(ended)]);
        let reply = tried(&world, under, |call, _| call.unwrap().call(request(first)));
        assert_eq!(
            reply.map(|reply| reply.replied),
            Ok(Replied::Acked),
            "{instant:?}"
        );
        assert_eq!(
            world.dials.get(),
            2,
            "{instant:?}: the error is dialled again"
        );
    }
}

/// A pattern whose end is left out: the acts that the fill sent hold their places, and the act it left
/// unsent, the fill of the last key, has no line.
#[test]
fn the_acts_sent_ahead_of_a_pattern_s_left_end_hold_their_places_and_the_unsent_have_no_line() {
    let world = World::new(&[]);
    let acts = pattern().acts();
    let sent = (acts.iter())
        .take_while(|act| (act.op, act.key + 1) != (Op::Fill, 8))
        .count();
    tried(&world, Under::default(), |call, _| {
        let mut call = call.unwrap();
        for act in &acts[..sent] {
            call.call(request(*act)).unwrap();
        }
    });
    let places: Vec<_> = world.tries().iter().map(|entered| entered.place).collect();
    assert_eq!(
        sent, 7,
        "premise: the fills of the seven keys ahead of the last"
    );
    assert_eq!(places, (0..7).map(Some).collect::<Vec<_>>());
}

/// The owner's endings record of the scripted fills' start, with one line for each of `ends`: the act, the
/// ending and the stage.
fn owner_s(world: &World, ends: &[(Act, Ending, Option<Phase>)]) {
    let mut record = endings::Record::new(world.dir(), (RUN, CYCLE), START, OWN);
    for (act, ending, phase) in ends {
        let ended = Ended {
            request: request(*act),
            ending: *ending,
            phase: *phase,
        };
        record.ended(ended, Some(7));
    }
    record.written(&endings::filed);
    assert_eq!(record.latched(), None);
}

/// The join. An act whose tries with a reply and whose lines are equal in count joins them in
/// order, the k-th try to the line of arrival k: a refused put prints the owner's number and stage, and a
/// joined line with no number prints `none`. An act with fewer lines than tries, one with more, and a try with
/// no reply read `unjoined`, and the lines of each such act are printed as `ENDING`, so the line that no reply
/// answers stands in the output. An act with no line prints no `ENDING`. `TRIES` counts the acts, the tries
/// and the unacknowledged ones, and states the longest time from an act's first send to the reply of its last
/// unacknowledged try: the second act's, one call, one pause and one call more.
#[test]
fn the_join_reads_equal_counts_in_order_and_each_other_try_unjoined_with_its_act_s_lines_as_ending()
{
    let ended = "the channel ended";
    let world = World::new(&[
        Answer::Acked,
        Answer::Refused,
        Answer::Refused,
        Answer::Acked,
        Answer::Refused,
        Answer::Acked,
        Answer::Ended(ended),
    ]);
    let acts = pattern().acts();
    let (begin, reserve, data) = (Some(Phase::Begin), Some(Phase::Reserve), Some(Phase::Data));
    let (exit, out) = tried(&world, Under::default(), |call, tries| {
        let mut call = call.unwrap();
        for act in &acts[..5] {
            assert_eq!(call.call(request(*act)).unwrap().replied, Replied::Acked);
        }
        drop(call);
        owner_s(
            &world,
            &[
                (acts[0], Ending::Published, data),
                (acts[1], Ending::Failed(3), begin),
                (acts[1], Ending::Failed(5), reserve),
                (acts[1], Ending::Published, data),
                // Fewer lines than tries: the refused try's line is not there.
                (acts[2], Ending::Published, data),
                // More lines than tries: the act that ended with no reply has its line.
                (acts[3], Ending::Late, None),
                (acts[3], Ending::Published, data),
            ],
        );
        let mut out = Vec::new();
        (tries.printed(0, &mut out), out)
    });
    assert_eq!(exit, 0);
    let cycle = CALL_US + DEFAULT_PAUSE_MS * 1000;
    let expected = [
        "TRY 0 fill 0 1 1 acked none data 100".to_owned(),
        "TRY 1 fill 1 1 1 refused 3 begin 100".to_owned(),
        "TRY 1 fill 1 1 2 refused 5 reserve 100".to_owned(),
        "TRY 1 fill 1 1 3 acked none data 100".to_owned(),
        "TRY 2 fill 2 1 1 refused unjoined unjoined 100".to_owned(),
        "TRY 2 fill 2 1 2 acked unjoined unjoined 100".to_owned(),
        "TRY 3 fill 3 1 1 none unjoined unjoined 100".to_owned(),
        "TRY 3 fill 3 1 2 acked unjoined unjoined 100".to_owned(),
        "TRY 4 fill 4 1 1 acked unjoined unjoined 100".to_owned(),
        "ENDING fill 2 1 1 published none data".to_owned(),
        "ENDING fill 3 1 1 late none none".to_owned(),
        "ENDING fill 3 1 2 published none data".to_owned(),
        format!(
            "TRIES acts=5 tries=9 unacknowledged=4 longest_us={} bound_ms=1000 pause_ms=10",
            cycle + CALL_US
        ),
    ];
    assert_eq!(printed(&out), expected);

    // No file: a start that armed no record. Each try reads `unjoined`, behind one bound of waiting.
    let world = World::new(&[Answer::Refused]);
    let (exit, out) = tried(&world, Under::default(), |call, tries| {
        call.unwrap().call(request(acts[0])).unwrap();
        let waited = world.now.get();
        let mut out = Vec::new();
        let exit = tries.printed(0, &mut out);
        assert_eq!(
            world.now.get() - waited,
            DEFAULT_BOUND_MS * 1000,
            "the join waits one bound for the owner's lines"
        );
        (exit, out)
    });
    assert_eq!(exit, 0);
    assert_eq!(
        printed(&out),
        [
            "TRY 0 fill 0 1 1 refused unjoined unjoined 100",
            "TRY 0 fill 0 1 2 acked unjoined unjoined 100",
            "TRIES acts=1 tries=2 unacknowledged=1 longest_us=100 bound_ms=1000 pause_ms=10",
        ]
    );
}

/// The join beside what the owner's record can hold of a fill: a cut last line, which is no line; a record
/// that its reader refuses, which joins nothing and is told on the error stream; lines whose arrivals are not
/// 1 to their count; and a reading that is absent, which `TRY` and `TRIES` print as `null`. With no
/// unacknowledged try `longest_us` reads `none`, and a fill that made no connection prints no line.
#[test]
fn the_join_takes_no_cut_line_no_refused_record_and_no_reading_that_is_absent() {
    let acts = pattern().acts();
    let data = Some(Phase::Data);
    let path = |world: &World| world.dir().join(record_name("endings", START));
    let joined = |world: &World, script: &[Request], spoil: &dyn Fn(&World)| {
        told_in(|| {
            tried(world, Under::default(), |call, tries| {
                let mut call = call.unwrap();
                for request in script {
                    let _ = call.call(*request);
                }
                drop(call);
                spoil(world);
                let mut out = Vec::new();
                (tries.printed(0, &mut out), printed(&out))
            })
        })
    };
    let first = request(acts[0]);

    // A cut last line: the owner was cut inside its second line.
    let world = World::new(&[Answer::Refused]);
    let ((exit, lines), _) = joined(&world, &[first], &|world| {
        owner_s(world, &[(acts[0], Ending::Failed(3), Some(Phase::Begin))]);
        let mut whole = std::fs::read(path(world)).unwrap();
        whole.extend_from_slice(br#"{"form":1,"run":"simul"#);
        std::fs::write(path(world), whole).unwrap();
    });
    assert_eq!(exit, 0);
    assert_eq!(
        lines[..3],
        [
            "TRY 0 fill 0 1 1 refused unjoined unjoined 100",
            "TRY 0 fill 0 1 2 acked unjoined unjoined 100",
            "ENDING fill 0 1 1 failed 3 begin",
        ]
    );

    // A record that the endings reader refuses.
    let world = World::new(&[]);
    let ((exit, lines), told) = joined(&world, &[first], &|world| {
        std::fs::write(path(world), "{\"form\":1,\"more\":2}\n").unwrap();
    });
    let refusal = "cell: cell-endings.2: line 1 is no line of the record".to_owned();
    assert_eq!((exit, told), (0, vec![refusal]));
    assert_eq!(lines[0], "TRY 0 fill 0 1 1 acked unjoined unjoined 100");

    // Two lines of one act whose arrivals are 1 and 1: equal in count, and no order to join by.
    let world = World::new(&[Answer::Refused]);
    let ((_, lines), _) = joined(&world, &[first], &|world| {
        owner_s(world, &[(acts[0], Ending::Published, data)]);
        let line = std::fs::read(path(world)).unwrap();
        std::fs::write(path(world), [line.clone(), line].concat()).unwrap();
    });
    assert_eq!(lines[0], "TRY 0 fill 0 1 1 refused unjoined unjoined 100");
    assert_eq!(lines[2], "ENDING fill 0 1 1 published none data");

    // A try with no reply counts for no arrival: the owner took no request of it, so the act's one line is
    // the acknowledged try's, the first with a reply, and the act prints no `ENDING`.
    let world = World::new(&[Answer::Unwritten("the channel: BrokenPipe")]);
    let ((_, lines), _) = joined(&world, &[first], &|world| {
        owner_s(world, &[(acts[0], Ending::Published, data)]);
    });
    assert_eq!(
        lines,
        [
            "TRY 0 fill 0 1 1 none unjoined unjoined 100",
            "TRY 0 fill 0 1 2 acked none data 100",
            "TRIES acts=1 tries=2 unacknowledged=1 longest_us=100 bound_ms=1000 pause_ms=10",
        ]
    );

    // An absent reading: the refused try's reply reading, the second of the fill.
    let world = World::new(&[Answer::Refused]);
    world.odd.borrow_mut().insert(1, Odd::Absent);
    let ((_, lines), _) = joined(&world, &[first], &|_| {});
    assert_eq!(
        lines,
        [
            "TRY 0 fill 0 1 1 refused unjoined unjoined null",
            "TRIES acts=1 tries=1 unacknowledged=1 longest_us=null bound_ms=1000 pause_ms=10",
        ]
    );

    // No unacknowledged try, and a refill, whose place is `null`.
    let world = World::new(&[]);
    let ((_, lines), _) = joined(&world, &[first, first], &|_| {});
    assert_eq!(
        lines,
        [
            "TRY 0 fill 0 1 1 acked unjoined unjoined 100",
            "TRY null fill 0 1 1 acked unjoined unjoined 100",
            "TRIES acts=2 tries=2 unacknowledged=0 longest_us=none bound_ms=1000 pause_ms=10",
        ]
    );

    // A fill that made no connection wrote no header: its end prints nothing and keeps its exit.
    let world = World::new(&[]);
    *world.dialled.borrow_mut() = VecDeque::from([Err("the owner's socket: NotFound")]);
    let (refused, exit, out) = tried(&world, Under::default(), |call, tries| {
        let mut out = Vec::new();
        (call.err(), tries.printed(1, &mut out), out)
    });
    assert_eq!(refused.as_deref(), Some("the owner's socket: NotFound"));
    assert_eq!(
        (exit, out.len(), world.dir().join(NAME).exists()),
        (1, 0, false)
    );

    // A standard output that refuses a line: the fill that ended at 0 ends at 1, and another exit stays.
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::StorageFull.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    for exit in [0, 2] {
        let world = World::new(&[]);
        let (ended, told) = told_in(|| {
            tried(&world, Under::default(), |call, tries| {
                call.unwrap().call(first).unwrap();
                tries.printed(exit, &mut Full)
            })
        });
        assert_eq!(ended, exit.max(1));
        assert_eq!(told, ["cell: standard output: StorageFull"]);
    }
}

/// A record of exactly [`RECORD_LIMIT`] bytes is read whole, and one byte more
/// is refused, not read as cut. A fill over the record at its bound says on the error stream, once, at the
/// append that takes it past the bound, that it goes on, sends each act and leaves the ledger of the bare
/// call; its end then reads no record back, prints no `TRY` line and ends at 1.
#[test]
fn the_reader_takes_a_record_of_its_bound_refuses_one_byte_more_and_the_fill_says_when_it_passes_it()
 {
    let world = World::new(&[]);
    let path = world.dir().join(NAME);
    // A standing fill whose lines fill the bound to the byte: each try's text pads its line to a megabyte.
    let padded = |seq: u64, bytes: usize| {
        let blank = Try {
            seq,
            place: None,
            op: "fill".to_owned(),
            key: 0,
            version: 1,
            attempt: 1,
            session: None,
            outcome: "none".to_owned(),
            why: Some(String::new()),
            send_us: None,
            reply_us: None,
        };
        let why = Some("x".repeat(bytes - line(&blank).len()));
        line(&Try { why, ..blank })
    };
    let head = standing(RUN, CYCLE);
    let megabyte = 1 << 20;
    let last = RECORD_LIMIT - head.len() - 255 * megabyte;
    let mut file = io::BufWriter::new(std::fs::File::create(&path).unwrap());
    file.write_all(head.as_bytes()).unwrap();
    for seq in 0..255 {
        file.write_all(padded(seq, megabyte).as_bytes()).unwrap();
    }
    file.write_all(padded(255, last).as_bytes()).unwrap();
    let file = file.into_inner().unwrap();
    assert_eq!(file.metadata().unwrap().len(), RECORD_LIMIT as u64);

    let whole = world.read();
    assert_eq!(
        (
            whole.parts.len(),
            whole.parts[0].tries.len(),
            whole.cut,
            whole.bytes
        ),
        (1, 256, false, RECORD_LIMIT)
    );
    file.set_len(RECORD_LIMIT as u64 + 1).unwrap();
    let past = format!("{NAME} passes {RECORD_LIMIT} bytes");
    assert_eq!(
        read(world.dir()),
        Err(past.clone()),
        "one byte above the bound"
    );
    file.set_len(RECORD_LIMIT as u64).unwrap();

    let bare = World::new(&[]);
    let (_, ledger) = looped(&bare, &mut Scripted(&bare));
    let ((filled, wrapped, exit, out), told) = told_in(|| {
        tried(&world, Under::default(), |call, tries| {
            let (filled, wrapped) = looped(&world, &mut call.unwrap());
            let mut out = Vec::new();
            (filled, wrapped, tries.printed(0, &mut out), out)
        })
    });
    assert_eq!(filled, Ok(()));
    assert!(
        wrapped == ledger,
        "each act is sent, and the ledger is the bare call's"
    );
    assert_eq!(world.asked.borrow().len(), pattern().acts().len());
    let passing =
        format!("cell: {past}: the fill goes on, and its end reads no record of that length back");
    assert_eq!(
        told,
        [passing, format!("cell: {past}")],
        "once at the append that passes the bound, and the refusal of the record at the fill's end"
    );
    assert_eq!(
        (exit, out.len()),
        (1, 0),
        "no line of a record that is not read back"
    );
}

/// The constant of the gated module is the text that the cell's channel returns for an owner of another run
/// or cycle: a peer that answers `foreign` under the connection's session, to the session check and to a fill.
#[test]
fn the_text_of_another_run_or_cycle_is_the_cell_s_channel_s_own() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;
    let setup = owner_setup();
    let listener = UnixListener::bind(setup.state.join(SOCKET)).unwrap();
    let peer = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut asks = BufReader::new(stream.try_clone().unwrap());
        for _ in 0..2 {
            let mut asked = String::new();
            asks.read_line(&mut asked).unwrap();
            let asked: serde_json::Value = serde_json::from_str(asked.trim_end()).unwrap();
            let id = &asked["id"];
            let told = format!(r#"{{"form":1,"id":{id},"session":{OWN},"outcome":"foreign"}}"#);
            (&stream).write_all(format!("{told}\n").as_bytes()).unwrap();
        }
    });
    let clock = clock_us as fn() -> Option<u64>;
    let of = (RUN, CYCLE, OWN);
    let mut remote = Remote::connect(&setup.state, of, 64, (clock, SPAN)).unwrap();
    let refused = remote.call(fill(1, 1, 0));
    peer.join().unwrap();
    assert_eq!(refused, Err(ANOTHER.to_owned()));
}

/// `served_through` sends `requests` through the wrapper to an owner of the simulated rig whose start arms
/// the endings record, under a bound of 1 ms and no pause on a clock that steps [`STEP_US`] a reading, and
/// ends the fill behind them. It returns the tenure, the replies as the wrapper handed
/// them up, the fill's exit with the lines it printed, and the record's tries.
type Served = (
    Tenured,
    Vec<Result<Reply, String>>,
    (i32, Vec<String>),
    Vec<Try>,
);

fn served_through(requests: &[Request]) -> Served {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let requested = AtomicBool::new(false);
    let dir = setup.state.clone();
    PLANT.with(|planted| *planted.borrow_mut() = Plant::default());
    std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _stop = Raised(&requested);
            let clock = clock_us as fn() -> Option<u64>;
            let largest = shape().largest().unwrap();
            let dial = || Remote::adopt(&dir, (RUN, CYCLE), largest, (clock, SPAN));
            let call = dial().unwrap();
            // The owner publishes its open record beside its first listening turn.
            let begun = std::time::Instant::now();
            let open = loop {
                match state::read(&dir, "cell-open.1").unwrap() {
                    Some(open) => break open,
                    None if begun.elapsed() < SPAN => std::thread::sleep(Duration::from_millis(1)),
                    None => panic!("the owner wrote no open record"),
                }
            };
            let open: serde_json::Value = serde_json::from_str(open.trim_end()).unwrap();
            // The fill's clock steps 100 us a reading, so the bound of 1 ms counts the same tries at every
            // load of the host: four an act with no acknowledgment. The join's pause between two reads of
            // the owner's record sleeps, so its ten readings of the bound leave the owner's last line time.
            let stepped = Cell::new(0);
            let clock = || Some(stepped.replace(stepped.get() + STEP_US));
            let seams = Seams {
                clock: &clock,
                pause: &|pace| std::thread::sleep(pace * 20),
                journal: &filed,
                seen: Seen {
                    boot: None,
                    host_time: false,
                },
            };
            let inputs = Inputs {
                bound_ms: 1,
                pause_ms: 0,
            };
            let tries = Tries::new(inputs, &Given::default(), seams);
            let fill = Fill {
                run: RUN,
                cycle: CYCLE,
                start: 1,
                session: open["session"].as_u64(),
                limit_s: 60,
            };
            let again: Dial<'_, _> = Box::new(dial);
            let mut tried = tries.begun(&dir, &fill, Vec::new(), (call, again)).unwrap();
            let replies: Vec<_> = requests.iter().map(|ask| tried.call(*ask)).collect();
            drop(tried);
            let mut out = Vec::new();
            let exit = tries.printed(0, &mut out);
            let mut read = read(&dir).unwrap().expect("the fill's record");
            (replies, (exit, printed(&out)), read.parts.remove(0).tries)
        });
        let run = Run {
            requested: Some(&requested),
            stops_at_open: false,
            endings: Some(&endings::filed),
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
        let (replies, ended, tries) = client.join().unwrap();
        (tenured, replies, ended, tries)
    })
}

/// The words of a printed line less its last, the time.
fn untimed(line: &str) -> &str {
    line.rsplit_once(' ').map_or(line, |(words, _)| words)
}

/// Over the simulated rig: a put of a version that already published, sent again, reads
/// `acked`: the owner admits the second request of the key and version, ends it `published` as its second
/// arrival, and each try joins its line.
#[test]
fn over_the_rig_a_put_of_a_version_that_already_published_sent_again_reads_acked() {
    let (tenured, replies, (exit, lines), tries) = served_through(&[fill(1, 1, 0), fill(1, 1, 0)]);
    assert_eq!(
        (tenured.open, &tenured.stopped, &tenured.ended),
        (Opened::Cold, &Stopped::Clean, &None),
        "{tenured:?}"
    );
    let replied: Vec<_> = (replies.iter())
        .map(|reply| reply.as_ref().map(|reply| reply.replied.clone()))
        .collect();
    assert_eq!(replied, [Ok(Replied::Acked), Ok(Replied::Acked)]);
    assert_eq!(tries.len(), 2, "one try an act: {tries:?}");
    assert_eq!(
        (exit, lines),
        (
            0,
            vec![
                "TRY null fill 1 1 1 acked none data 100".to_owned(),
                "TRY null fill 1 1 1 acked none data 100".to_owned(),
                "TRIES acts=2 tries=2 unacknowledged=0 longest_us=none bound_ms=1 pause_ms=0"
                    .to_owned(),
            ]
        )
    );
}

/// Over the simulated rig with the owner's record armed: the standing script around one key,
/// sent through the wrapper. Each acknowledged try joins a line with no number and prints `none`. The two
/// fills that the owner refuses, each behind an invalidation that covers its version, are sent again inside
/// the bound, and each of their tries prints the owner's status 30 at `begin`; the invalidation that the
/// client refuses is sent again as well, and each of its tries joins a line with no number. The gets pass
/// through with no line. `TRIES` states the bound and the pause. The loop above sees the standing script's
/// replies: one reply an act.
#[test]
fn over_the_rig_the_script_around_one_key_prints_each_try_s_status_and_tries_with_the_bound_and_pause()
 {
    let requests = [
        fill(1, 1, 0),
        get(1, 0),
        invalidate(1, 1),
        get(1, 0),
        fill(1, 0, 0),
        fill(1, 2, 0),
        get(1, 0),
        invalidate(1, 0),
        invalidate(1, 2),
        get(1, 0),
        fill(1, 2, 0),
        fill(1, 3, 0),
        get(1, 0),
    ];
    let (tenured, replies, (exit, lines), tries) = served_through(&requests);
    assert_eq!(
        (tenured.open, &tenured.stopped, &tenured.ended),
        (Opened::Cold, &Stopped::Clean, &None),
        "{tenured:?}"
    );
    let folded: Vec<&str> = (replies.iter())
        .map(|reply| match reply.as_ref().map(|reply| &reply.replied) {
            Ok(Replied::Acked) => "acked",
            Ok(Replied::Hit { .. }) => "hit",
            Ok(Replied::Miss) => "miss",
            Ok(Replied::Refused) => "refused",
            Ok(Replied::Error) => "error",
            _ => "another",
        })
        .collect();
    let standing = [
        "acked", "hit", "acked", "miss", "refused", "acked", "hit", "error", "acked", "miss",
        "refused", "acked", "hit",
    ];
    assert_eq!(
        folded, standing,
        "the standing script's replies: {replies:?}"
    );
    assert_eq!(exit, 0, "{lines:?}");
    // One act with no acknowledgment is four tries under the stepped clock, each one step long, and the
    // act's time from its first send to its last reply is the bound.
    fn again<'w>(op: &'w str, version: u64, told: &'w str) -> impl Iterator<Item = String> + 'w {
        (1..=4).map(move |attempt| format!("TRY null {op} 1 {version} {attempt} {told} 100"))
    }
    fn once(op: &str, version: u64, told: &str) -> impl Iterator<Item = String> {
        std::iter::once(format!("TRY null {op} 1 {version} 1 {told} 100"))
    }
    let tally = "TRIES acts=8 tries=17 unacknowledged=12 longest_us=1000 bound_ms=1 pause_ms=0";
    let expected: Vec<String> = once("fill", 1, "acked none data")
        .chain(once("invalidate", 1, "acked none none"))
        .chain(again("fill", 0, "refused 30 begin"))
        .chain(once("fill", 2, "acked none data"))
        .chain(again("invalidate", 0, "error none none"))
        .chain(once("invalidate", 2, "acked none none"))
        .chain(again("fill", 2, "refused 30 begin"))
        .chain(once("fill", 3, "acked none data"))
        .chain(std::iter::once(tally.to_owned()))
        .collect();
    assert_eq!(lines, expected);
    assert_eq!(tries.len(), 17, "one TRY line a try, and no ENDING");
}

/// A writer that raises the owner's kill at the flush of the line `INSTANT`.
struct Killing<'k> {
    text: Vec<u8>,
    kill: &'k AtomicBool,
}

impl io::Write for Killing<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let last = self.text.rsplit(|byte| *byte == b'\n').nth(1);
        if last.is_some_and(|line| line.starts_with(b"INSTANT ")) {
            self.kill.store(true, Ordering::Release);
        }
        Ok(())
    }
}

/// Over the simulated rig: a kill on the flushed `INSTANT` line ends the channel of
/// the act in flight, and the fill exits 0 through the wrapper: the try in flight is entered with the
/// channel's text and handed back at once, so the fill reads the cut from that text, and the fill's one dial
/// stays its only one. A wrapper that dialled the error again is red at the count of dials.
#[test]
fn a_kill_on_the_flushed_instant_line_exits_0_through_the_wrapper_behind_the_fill_s_one_dial() {
    let instant = Instant::PayloadWrite;
    let held = given(Some(instant));
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let rigs = (&mut rig, &mut doubled);
    let (first, (exit, out, dials), parks) =
        tenure_over(&cycle, rigs, (1, &held), untouched(), |kill| {
            let dials = Cell::new(0);
            let dial = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                dials.set(dials.get() + 1);
                commands::remote(exercise, acts, opening)
            };
            // The bound is longer than any hold of the act in flight, so a wrapper that dialled the error
            // again would dial at every load of the host. Behind the fill the clock steps a minute a
            // reading, so the join's one bound of waiting for a record that this start did not arm is
            // four readings.
            let stepping = Cell::new(None::<u64>);
            let clock = || match stepping.get() {
                Some(now) => stepping.replace(Some(now + 60_000_000)),
                None => clock_us(),
            };
            let seams = Seams {
                clock: &clock,
                ..Seams::host()
            };
            let inputs = Inputs {
                bound_ms: 200_000,
                ..Inputs::default()
            };
            let tries = Tries::new(inputs, &held, seams);
            let mut out = Killing {
                text: Vec::new(),
                kill,
            };
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let connect = tries.connecting(dial);
            let exit = filling(exercise, own_euid(), &held, connect, timing, &mut out);
            stepping.set(clock_us());
            (
                tries.printed(exit, &mut out),
                printed(&out.text),
                dials.get(),
            )
        });
    assert!(matches!(first.stopped, Stopped::Unproven(_)), "{first:?}");
    assert_eq!((exit, dials, parks), (0, 1, 1), "{out:?}");
    assert!(out[0].starts_with("HELD "), "{out:?}");
    assert_eq!(out[1], format!("INSTANT {}", instant.word()));
    let tries = read(cycle.dir()).unwrap().expect("the fill's record");
    let tries = &tries.parts[0].tries;
    let (cut, acked) = tries.split_last().expect("the try in flight");
    assert_eq!(
        (cut.outcome.as_str(), cut.why.as_deref(), cut.session),
        ("none", Some("the channel ended"), None),
        "the try that the kill cut: {cut:?}"
    );
    assert!(acked.iter().all(|entered| entered.outcome == "acked"));
    assert_eq!(
        cycle.ledger().lines.len(),
        acked.len(),
        "a row for each acknowledged act, and none for the act in flight"
    );
    let printed = &out[2..];
    assert_eq!(printed.len(), tries.len() + 1, "{printed:?}");
    let (tally, lines) = printed.split_last().unwrap();
    assert!(
        untimed(lines.last().unwrap()).ends_with(" none unjoined unjoined"),
        "{lines:?}"
    );
    let counted = format!(
        "TRIES acts={} tries={} unacknowledged=1 ",
        tries.len(),
        tries.len()
    );
    assert!(tally.starts_with(&counted), "{tally}");
}

/// Over the simulated rig: the whole fill of a cycle through the wrapper. A run that sets neither of the two
/// words and meets no refusal leaves the ledger that the fill over the bare connect leaves, byte for byte,
/// and ends at 0 as that fill does. It prints one `TRY` line an act behind the fill, each `acked` at its first
/// try, and `TRIES` with the defaults; the bare fill leaves no record and prints none of them.
#[test]
fn over_the_rig_a_whole_fill_through_the_wrapper_leaves_the_bare_fill_s_ledger_and_its_exit() {
    let filled = |wrapped: bool| {
        let given = Given::default();
        let cycle = Cycle::new();
        let exercise = &cycle.exercise;
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let rigs = (&mut rig, &mut doubled);
        let (_, (exit, out), _) = tenure_over(&cycle, rigs, (1, &given), untouched(), |_| {
            let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
            let mut out = Vec::new();
            let exit = match wrapped {
                true => {
                    let tries = Tries::new(Inputs::default(), &given, Seams::host());
                    let connect = tries.connecting(commands::remote);
                    let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
                    tries.printed(exit, &mut out)
                }
                false => filling(
                    exercise,
                    own_euid(),
                    &given,
                    commands::remote,
                    timing,
                    &mut out,
                ),
            };
            (exit, printed(&out))
        });
        let ledger = std::fs::read(cycle.dir().join(LEDGER)).unwrap();
        let tries = read(cycle.dir()).unwrap();
        (exit, out, ledger, tries, cycle.acts.acts())
    };
    let (bare_exit, bare_out, bare_ledger, none, acts) = filled(false);
    let (exit, out, ledger, tries, _) = filled(true);
    assert_eq!((bare_exit, exit), (0, 0));
    assert!(
        ledger == bare_ledger && !ledger.is_empty(),
        "the ledger of the fill over the bare connect, byte for byte"
    );
    assert_eq!(
        (none, bare_out.len()),
        (None, 0),
        "the bare fill's record and lines"
    );
    let tries = tries.expect("the fill's record").parts.remove(0).tries;
    let expected: Vec<String> = (0..)
        .zip(&acts)
        .map(|(place, act): (u64, &Act)| {
            let (op, key, version) = (act.op.word(), act.key, act.version);
            format!("TRY {place} {op} {key} {version} 1 acked unjoined unjoined")
        })
        .collect();
    let (tally, lines) = out.split_last().expect("the line TRIES");
    let untimed: Vec<&str> = lines.iter().map(|line| untimed(line)).collect();
    assert_eq!(untimed, expected);
    assert_eq!(tries.len(), acts.len(), "one line an act");
    let counted = format!(
        "TRIES acts={0} tries={0} unacknowledged=0 longest_us=none bound_ms=1000 pause_ms=10",
        acts.len()
    );
    assert_eq!(*tally, counted);
}

/// A state directory with less room than a fill reserves. The standing fill looks at its reserve of eight
/// entries ahead of its connect and refuses the directory at 2, so the fill dials nothing and the record,
/// which is one entry of that reserve, is not created in a directory the fill refused.
#[test]
fn a_directory_with_less_room_than_a_fill_reserves_is_refused_ahead_of_the_connect_and_takes_no_record()
 {
    let given = Given::default();
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let rigs = (&mut rig, &mut doubled);
    let (_, (exit, dials, printed, told), _) =
        tenure_over(&cycle, rigs, (1, &given), untouched(), |_| {
            // Fillers up to the count at which the fill's look refuses the directory, and three more, so an
            // entry that the owner moves meanwhile leaves the look's answer.
            let stood = std::fs::read_dir(dir).unwrap().count();
            let (mut fillers, mut past) = (0, 0);
            while past < 3 {
                std::fs::write(dir.join(format!("filler-{fillers}")), b"").unwrap();
                fillers += 1;
                let near = stood + fillers + 64 > SCAN_ENTRIES - FILL_RESERVE;
                past += usize::from(near && reserved(dir, "fill", FILL_RESERVE).is_err());
            }
            let dials = Cell::new(0);
            let dial = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
                dials.set(dials.get() + 1);
                commands::remote(exercise, acts, opening)
            };
            let ((exit, printed), told) = told_in(|| {
                let tries = Tries::new(Inputs::default(), &given, Seams::host());
                let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
                let mut out = Vec::new();
                let connect = tries.connecting(dial);
                let exit = filling(exercise, own_euid(), &given, connect, timing, &mut out);
                (tries.printed(exit, &mut out), out.len())
            });
            (exit, dials.get(), printed, told)
        });
    let reserve = format!(
        "cell: the state directory: QuotaExceeded; fill reserves {FILL_RESERVE} of the scan's {SCAN_ENTRIES} entries"
    );
    assert!(
        told.first().is_some_and(|line| line.starts_with(&reserve)),
        "{told:?}"
    );
    assert_eq!(
        (exit, dials, printed, dir.join(NAME).exists()),
        (2, 0, 0, false),
        "no dial, no line and no record in a directory the fill refused"
    );
}
