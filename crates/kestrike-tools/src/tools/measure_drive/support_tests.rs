//! What the driver's cases share: a small workload of kind `io2-served` with its tape and its plan, a rig
//! around the stand-in that plants faults and records what the driver asked of the client, and a
//! reader of the samples file the driver wrote.
//!
//! A case takes a request's key and its sizes from the tape's rows, read through the repository's
//! JSON reader, a steady request's tape time from its place among the steady requests and the
//! rate of its case's workload, and a key's content from a second copy of the rule, so those
//! expected values come
//! from code apart from the driver's own files. The rows a stopped run leaves and some stamps of
//! the schedule cases are compared with a run of the driver on a rig without the fault under
//! test. The busy cases of the read-back and of the saturation place their busy spans by such a
//! run: at the steady phase's end, behind which one read-back case also takes the file's lines
//! through the read-back's opening line and the stamp and the turns of its closing line, or at
//! the saturation's begin. Their counts of requests come from the tape and the plan.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::{
    Admission, Bound, Client, Counters, Decided, Decision, Phase, Plan, Poll, Port, Readings,
    StandIn, Stop, TURN_US, Tape,
};
use crate::measure::reader::{Value, parse};
use crate::measure::tape;
use crate::measure::workload::Workload;

pub(super) const SEED: u64 = 1;
/// The steady requests a second of [`WORKLOAD`], which the checks of a case at the fixture's
/// rate read. A case of another rate reads its own through [`Case::due_us`], and [`at_rate`]
/// replaces this rate in the fixture's text.
pub(super) const RATE: u64 = 30;
pub(super) const CONCURRENCY: usize = 3;
pub(super) const POPULATION: u64 = 12;

/// The tape time of steady request `at` of a phase that begins at `begin_us`. It reads the
/// fixture's rate: a check that may run a case of another rate calls [`Case::due_us`].
pub(super) fn due_us(begin_us: u64, at: usize) -> u64 {
    begin_us + at as u64 * 1_000_000 / RATE
}

/// The sizes of the kind's workload over 128, so a run of the three phases compares few bytes: 60
/// steady requests at offsets that mostly stand between two turns, a tenth of them misses, and one
/// second of saturation.
pub(super) const WORKLOAD: &str = r#"{
 "kind": "io2-served",
 "inputs": [],
 "sizes": {
  "object_bytes": [64, 123, 1883, 63],
  "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1],
  "large_object_bytes": 1883,
  "volume_gib": 1,
  "population_objects": 12,
  "keys": "uniform"
 },
 "rates": {"concurrency": 3, "requests_per_second": 30, "miss_share": 0.1, "raw_flush": false},
 "durations": {"steady_s": 2, "saturation_s": 1, "restart_span_s": 2, "refill_cap_s": 2},
 "seeds": [1, 2]
}
"#;

/// The tape of `workload` for [`SEED`], as the repository's tape writer gives it.
pub(super) fn tape_of(workload: &Workload) -> String {
    let mut written = Vec::new();
    tape::write(workload, SEED, &mut written).expect("the tape is written");
    String::from_utf8(written).expect("the tape is UTF-8")
}

/// The tape of [`WORKLOAD`] for [`SEED`].
pub(super) fn tape_text() -> String {
    tape_of(&Workload::read(WORKLOAD.as_bytes()).expect("the workload reads"))
}

/// Writes `text` as the file `name` of `directory` and returns its path.
pub(super) fn written(directory: &Path, name: &str, text: &str) -> PathBuf {
    let path = directory.join(name);
    let mut file = std::fs::File::create_new(&path).expect("the file is made");
    file.write_all(text.as_bytes())
        .expect("the file is written");
    path
}

/// One row of the tape as its writer wrote it, with the sizes of its class.
#[derive(Clone, Copy, Debug)]
pub(super) struct Asked {
    pub(super) key: u64,
    pub(super) metadata: usize,
    pub(super) body: usize,
}

impl Asked {
    /// The PUT of the row's object as a client is offered it: the key, and the metadata and the
    /// body that the sizes of the row's class cut from the key's content, which the second copy
    /// of the rule gives.
    pub(super) fn put(&self) -> (u64, Vec<u8>, Vec<u8>) {
        let stream = content(self.key, self.metadata + self.body);
        let (metadata, body) = stream.split_at(self.metadata);
        (self.key, metadata.to_vec(), body.to_vec())
    }
}

pub(super) struct Case {
    pub(super) tape: Tape,
    /// The steady requests a second, as the workload's `requests_per_second` gives them.
    rate: u64,
    /// The span in which the saturation phase sends, as the workload's `saturation_s` gives it.
    pub(super) saturation_us: u64,
    pub(super) load: Vec<Asked>,
    pub(super) steady: Vec<Asked>,
    pub(super) saturation: Vec<Asked>,
}

fn whole(value: &Value) -> u64 {
    match value {
        Value::Integer(number) => *number,
        other => panic!("{other:?} is no whole number"),
    }
}

fn or_null(value: &Value) -> Option<u64> {
    (*value != Value::Null).then(|| whole(value))
}

fn string(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        other => panic!("{other:?} is no string"),
    }
}

fn member<'v>(value: &'v Value, name: &str) -> Option<&'v Value> {
    let Value::Object(members) = value else {
        return None;
    };
    let found = members.iter().find(|(key, _)| key == name);
    found.map(|(_, value)| value)
}

impl Case {
    /// The case of [`WORKLOAD`].
    pub(super) fn new() -> Case {
        Case::of(WORKLOAD)
    }

    /// The case of the workload `text`, with its plan and its tape for [`SEED`]. The steady
    /// requests are the open section's rows, as many as the workload's rate gives its steady
    /// span.
    pub(super) fn of(text: &str) -> Case {
        let workload = Workload::read(text.as_bytes()).expect("the workload reads");
        let tape_text = tape_of(&workload);
        let plan = Plan::new(
            "case",
            workload.object_bytes(),
            workload.metadata_bytes(),
            workload.concurrency(),
            workload.steady_s(),
            workload.saturation_s(),
            workload.sha256(),
        )
        .expect("the plan holds the workload's values");
        let tape = Tape::read(&tape_text, plan).expect("the tape reads");
        let mut sections: Vec<Vec<Asked>> = Vec::new();
        for line in tape_text.lines().skip(1) {
            match parse(line.as_bytes()).expect("a tape line is JSON") {
                Value::Array(row) => {
                    let class = whole(&row[3]) as usize;
                    let asked = Asked {
                        key: whole(&row[2]),
                        metadata: workload.metadata_bytes()[class] as usize,
                        body: workload.object_bytes()[class] as usize,
                    };
                    sections.last_mut().expect("a section is open").push(asked);
                }
                _ => sections.push(Vec::new()),
            }
        }
        let [load, steady, saturation] = <[Vec<Asked>; 3]>::try_from(sections).expect("three");
        let taken = (workload.requests_per_second() * workload.steady_s()) as usize;
        assert_eq!(
            steady.len(),
            taken,
            "the open section holds the steady rows"
        );
        Case {
            tape,
            rate: workload.requests_per_second(),
            saturation_us: workload.saturation_s() * 1_000_000,
            load,
            steady,
            saturation,
        }
    }

    /// The tape time of steady request `at` of a phase that begins at `begin_us`, by the rate
    /// of this case's workload: `begin_us` plus `floor(at * 1,000,000 / rate)`.
    pub(super) fn due_us(&self, begin_us: u64, at: usize) -> u64 {
        begin_us + at as u64 * 1_000_000 / self.rate
    }

    /// Runs `drive` on `rig` and returns the file it wrote with how it ended. A rig's clock, its
    /// store and its records are one run's, so a rig runs one driver.
    pub(super) fn run<E>(
        &self,
        rig: &mut Rig,
        drive: impl FnOnce(&mut Rig, &Tape, &mut Vec<u8>) -> Result<(), E>,
    ) -> (File, Result<(), E>) {
        assert_eq!(rig.calls, 0, "a rig runs one driver");
        let mut out = Vec::new();
        let ended = drive(rig, &self.tape, &mut out);
        let text = String::from_utf8(out).expect("the samples file is UTF-8");
        (File::read(&text), ended)
    }

    /// Runs the driver on `rig` and returns the file of a run that closed.
    pub(super) fn closes(&self, rig: &mut Rig) -> File {
        let (file, ended) = self.run(rig, drive);
        assert!(ended.is_ok(), "the run closes: {ended:?}");
        let last = file.last();
        assert!(last.starts_with("{\"closed\":"), "the run closes: {last}");
        file
    }

    /// The count of GETs of `key` among the first `requests` steady requests.
    pub(super) fn steady_gets_of(&self, key: u64, requests: usize) -> usize {
        let of_key = |asked: &&Asked| asked.key == key;
        self.steady[..requests].iter().filter(of_key).count()
    }

    /// The place of steady request `at` among the GETs of its key: the count of them ahead of it.
    pub(super) fn steady_place(&self, at: usize) -> usize {
        self.steady_gets_of(self.steady[at].key, at)
    }

    /// The key of saturation request `at` of the tape's first cycle and its place among the GETs
    /// of that key in a run with no fault: behind the steady phase's and the saturation requests
    /// ahead of it. A loaded key has no read-back.
    pub(super) fn saturation_get(&self, at: usize) -> (u64, usize) {
        let key = self.saturation[at].key;
        let ahead = self.saturation[..at]
            .iter()
            .filter(|asked| asked.key == key);
        (
            key,
            self.steady_gets_of(key, self.steady.len()) + ahead.count(),
        )
    }
}

/// The driver on `rig`, writing to `out`.
pub(super) fn drive(rig: &mut Rig, tape: &Tape, out: &mut Vec<u8>) -> Result<(), Stop> {
    super::drive(rig, tape, false, None, out)
}

/// A second copy of the content rule: byte `at` of the stream of `key` is byte `at % 8`, in little
/// endian, of the SplitMix64 output for the state `splitmix(key) + at / 8`.
pub(super) fn content(key: u64, bytes: usize) -> Vec<u8> {
    let splitmix = |state: u64| {
        let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let first = splitmix(key);
    let byte = |at: usize| splitmix(first.wrapping_add(at as u64 / 8)).to_le_bytes()[at % 8];
    (0..bytes).map(byte).collect()
}

/// What the rig's client reads where the stand-in reads 0 and names nothing: its clock starts
/// above 0, its wall clock and its one member are no zero, and its owner follows the key.
pub(super) const ORIGIN_US: u64 = 7_000_000_123;
pub(super) const UNIX_US: u64 = 1_797_300_000_000_000;
pub(super) const MEMBER: (&str, u64) = ("window", 8);

/// The owner the rig names for a request of `key`: none for every fourth key.
pub(super) fn owner(key: u64) -> Option<u64> {
    (key % 4 != 3).then_some(key % 4)
}

/// The microseconds behind a call's admission at which the rig's engine admits its request.
pub(super) const ENGINE_US: u64 = 7;

/// How far behind a call's admission the rig reports its engine's admission of a request of
/// `key`: two turns later, behind the end of a request the rig decides at once, for one key in
/// four, no instant for another, and inside the request's turn for the other two.
pub(super) fn engine(key: u64) -> Option<u64> {
    match key % 4 {
        1 => Some(2 * TURN_US + ENGINE_US),
        2 => None,
        _ => Some(ENGINE_US),
    }
}

/// What a rig does to one decision of the stand-in.
#[derive(Clone, Debug)]
pub(super) enum Change {
    /// Flips one bit of the byte at this offset of a hit's metadata and body.
    Flip(usize),
    /// Drops the last byte of a hit's body.
    Short,
    /// Adds one byte behind a hit's body.
    Long,
    /// Drops the last byte of a hit's metadata and leaves the body whole.
    ShortMetadata,
    /// Adds one byte behind a hit's metadata, the body's first, and leaves the body whole.
    LongMetadata,
    /// Moves the last byte of a hit's metadata to the head of its body: the returned bytes are
    /// the content's, split one byte early, so both parts differ from the content's.
    SplitEarly,
    /// Moves the first byte of a hit's body to the end of its metadata: the returned bytes are
    /// the content's, split one byte late, so both parts differ from the content's.
    SplitLate,
    /// Returns no byte of a hit's metadata and leaves the body whole.
    NoMetadata,
    /// Returns no byte of a hit's body and leaves the metadata whole.
    NoBody,
    /// Hands this decision over in the stand-in's place. The stand-in's store stays as the
    /// request left it: a PUT handed over as refused or failed is published there, and a later
    /// GET of its key hits.
    To(Decision),
    /// Hands the decision over this many of the rig's turns late. A turn the rig makes long is
    /// one turn.
    Hold(u64),
    /// Reports this reading of the rig's clock as the instant of the engine's admission.
    Engine(u64),
}

/// The operation of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Call {
    Get,
    Put,
}

/// A request as a case names it: its operation, its key and its place among the admitted
/// requests of that operation and key, counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Named {
    call: Call,
    key: u64,
    place: usize,
}

/// The offers, turns and clock reads a rig takes from one driver. The longest run of the cases
/// spends 20,746 of them, so the bound is some five times
/// that. A driver that never ends its run, also one that waits on the clock and takes no
/// turn, fails its case at this count in place of hanging it.
pub(super) const CALLS: usize = 100_000;

/// The microseconds by which the CPU time of a rig's runtime thread rises from one read of the
/// rig's counters to the next, where the rig gives such a reading.
pub(super) const CPU_STEP_US: u64 = 40;

/// The stand-in with planted faults. The rig's records, its busy span and its long turn are on the
/// stand-in's clock, which is a run's sample clock where the driver takes its zero from the client
/// and neither a [`Slow`] writer, nor a read of the rig's counters, nor an offer moves the rig's
/// clock. A case reads the calls answered `busy`, the admitted GETs and the turns through
/// [`Rig::busy`], [`Rig::gets`] and [`Rig::turns`], which refuse a rig whose clock moved, and
/// the turns' ends, which the rig stamps on the sample clock itself, through
/// [`Rig::turn_ends`]. A case that reads the stand-in's clock on purpose, on a rig whose clock
/// moved, reads the three records through [`Rig::on_the_stand_in_clock`].
#[derive(Default)]
pub(super) struct Rig {
    inner: StandIn,
    /// Every call is answered `busy` while the stand-in's clock reads inside this span.
    pub(super) busy_us: Range<u64>,
    /// A client turn that takes the stand-in's clock into this span lasts until the span's end.
    pub(super) long_us: Range<u64>,
    /// The rig hands the stand-in's decisions of a turn over in the reverse of their admission.
    pub(super) reversed: bool,
    /// Each request whose decision changes, with its change.
    changes: Vec<(Named, Change)>,
    /// The count of decisions the rig changed.
    pub(super) changed: usize,
    /// The rig's count of the driver's offers and turns in the turn that last handed over a
    /// decision the rig changed, a decision it held back apart.
    pub(super) changed_at: Option<usize>,
    /// Each call answered `busy`: the clock at the call, its operation and its key.
    busy: Vec<(u64, Call, u64)>,
    /// Each admitted GET: the clock at its call and its key.
    gets: Vec<(u64, u64)>,
    /// Each admitted PUT: its key, its metadata and its body.
    pub(super) puts: Vec<(u64, Vec<u8>, Vec<u8>)>,
    /// Each admitted call in the order of admission: its operation, its key and the count of
    /// requests the rig held admitted directly behind its admission, itself among them.
    pub(super) admissions: Vec<(Call, u64, usize)>,
    /// The microseconds one offer takes on the rig's clock, whatever the rig answers it.
    pub(super) offer_us: u64,
    /// The microseconds the driver's offers have added to the rig's clock.
    offered_us: u64,
    /// The microseconds one read of the rig's counters takes on its clock.
    pub(super) bound_us: u64,
    /// Each read of the rig's counters: the phase and the bound the driver named, the rig's
    /// clock as the read began, and what the rig answered.
    pub(super) bounds: Vec<(Phase, Bound, u64, Counters)>,
    /// The microseconds the reads of the rig's counters have added to its clock.
    read_us: u64,
    /// Whose thread turns the rig's poll: the driver's where this is `None`. Otherwise a thread
    /// of a runtime, which gives no count of its turns where the inner value is `None`, and
    /// else that value at the rig's first read of its counters and one more at each later read.
    pub(super) runtime: Option<Option<u64>>,
    /// What a runtime's thread reads of its own clock and of its turns at the rig's first
    /// read of its counters, where the rig's runtime gives such readings: the thread's CPU
    /// time in microseconds, which each later read answers [`CPU_STEP_US`] higher, and its
    /// longest turn in microseconds, which each later read answers one higher. The rig answers
    /// the longest turn at every bound, an opening one among them.
    pub(super) timed: Option<(u64, u64)>,
    /// The name of a second member, at 7, that the rig's header states where this holds one.
    pub(super) member: Option<String>,
    /// The clock at each turn's start and the count of requests in flight there.
    turns: Vec<(u64, usize)>,
    /// The sample clock at each turn's end.
    turn_ends: Vec<u64>,
    /// The microseconds a [`Slow`] writer of this rig has added to the rig's clock.
    written_us: Rc<Cell<u64>>,
    /// The requests the stand-in has yet to decide, by their tokens, each with the rig's clock
    /// at its admission.
    named: HashMap<u64, (Named, u64)>,
    places: HashMap<(Call, u64), usize>,
    /// The decisions the rig holds back, each with the count of the rig's later turns that hold
    /// it still.
    held: Vec<(u64, Decided)>,
    /// The count of the driver's offers and turns. A read of the rig's counters is neither.
    pub(super) calls: usize,
    /// The count of its turns from which the rig names itself as what asks the run to stop,
    /// and `None` for a rig that asks for no stop.
    pub(super) asks: Option<usize>,
    /// The count of the driver's reads of the rig's clock.
    reads: Cell<usize>,
}

impl Rig {
    /// A rig that changes the decision of the GET of `key` at `place`.
    pub(super) fn get(key: u64, place: usize, change: Change) -> Rig {
        Rig::default().and_get(key, place, change)
    }

    /// The rig with a change of the decision of the GET of `key` at `place` beside its others.
    pub(super) fn and_get(self, key: u64, place: usize, change: Change) -> Rig {
        self.and(Call::Get, key, place, change)
    }

    /// A rig that changes the decision of the PUT of `key` at `place`.
    pub(super) fn put(key: u64, place: usize, change: Change) -> Rig {
        Rig::default().and_put(key, place, change)
    }

    /// The rig with a change of the decision of the PUT of `key` at `place` beside its others.
    pub(super) fn and_put(self, key: u64, place: usize, change: Change) -> Rig {
        self.and(Call::Put, key, place, change)
    }

    fn and(mut self, call: Call, key: u64, place: usize, change: Change) -> Rig {
        self.changes.push((Named { call, key, place }, change));
        self
    }

    /// Refuses to read the rig's records against a file's stamps where the two stand on two
    /// clocks: the records stand on the stand-in's clock, which is a run's sample clock only
    /// where neither a [`Slow`] writer, nor a read of the rig's counters, nor an offer moved the
    /// rig's clock.
    fn on_the_sample_clock(&self) {
        let moved_us = self.written_us.get() + self.read_us + self.offered_us;
        assert_eq!(
            moved_us, 0,
            "the rig's records stand on the stand-in's clock, which a writer, a read of the counters or an offer left {moved_us} us behind the sample clock"
        );
    }

    /// Each call the rig answered `busy`, in the order of the calls: the stand-in's clock at
    /// the call, its operation and its key.
    pub(super) fn busy(&self) -> &[(u64, Call, u64)] {
        self.on_the_sample_clock();
        &self.busy
    }

    /// Each GET the rig admitted, in the order of admission: the stand-in's clock at its call
    /// and its key.
    pub(super) fn gets(&self) -> &[(u64, u64)] {
        self.on_the_sample_clock();
        &self.gets
    }

    /// Each turn of the rig: the stand-in's clock at its start and the count of requests in
    /// flight there.
    pub(super) fn turns(&self) -> &[(u64, usize)] {
        self.on_the_sample_clock();
        &self.turns
    }

    /// The sample clock at the end of each turn of the rig. The rig stamps an end with its own
    /// clock, the stand-in's and what a writer, a read of the counters and an offer added to
    /// it, so the ends stand on the sample clock on every rig and no rig is refused.
    pub(super) fn turn_ends(&self) -> &[u64] {
        &self.turn_ends
    }

    /// The calls answered `busy`, the admitted GETs and the turns as they stand on the
    /// stand-in's clock, on a rig whose clock moved as on any other. It is the one read for a
    /// case that reads that clock on purpose and holds it to no stamp of a file but through
    /// the time that moved the rig's clock; every other case reads through [`Rig::busy`],
    /// [`Rig::gets`] and [`Rig::turns`], which refuse such a rig.
    pub(super) fn on_the_stand_in_clock(&self) -> OnTheStandInClock<'_> {
        OnTheStandInClock {
            busy: &self.busy,
            gets: &self.gets,
            turns: &self.turns,
        }
    }

    /// The count of requests in flight at the start of each turn that starts inside `span_us`,
    /// a span of a file's stamps.
    pub(super) fn flying_in(&self, span_us: &Range<u64>) -> Vec<usize> {
        self.on_the_sample_clock();
        let turns = self.turns.iter();
        let turns = turns.filter(|(at_us, _)| span_us.contains(at_us));
        turns.map(|(_, flying)| *flying).collect()
    }

    /// The keys of the GETs the rig admitted inside `span_us`, a span of a file's stamps, in
    /// the order of their admission.
    pub(super) fn gets_in(&self, span_us: &Range<u64>) -> Vec<u64> {
        self.on_the_sample_clock();
        let gets = self.gets.iter();
        let gets = gets.filter(|(at_us, _)| span_us.contains(at_us));
        gets.map(|(_, key)| *key).collect()
    }

    /// A samples writer that moves this rig's clock at each line it takes.
    pub(super) fn slow_writer(&self) -> Slow {
        Slow {
            out: Vec::new(),
            line_starts_us: Vec::new(),
            written_us: Rc::clone(&self.written_us),
        }
    }

    /// Counts one offer or one turn of the driver against [`CALLS`].
    fn spend(&mut self) {
        self.calls += 1;
        self.bounded();
    }

    /// Holds the driver's offers, turns and reads of the clock to [`CALLS`].
    fn bounded(&self) {
        let spent = self.calls + self.reads.get();
        let (now_us, flying) = (self.inner.now_us(), self.named.len() + self.held.len());
        assert!(
            spent <= CALLS,
            "the driver has not ended its run in {CALLS} offers, turns and clock reads: the clock reads {now_us} us with {flying} requests in flight"
        );
    }

    /// The rig's clock: the stand-in's behind the rig's origin, and what a [`Slow`] writer, the
    /// reads of the rig's counters and the driver's offers have added to it.
    fn clock_us(&self) -> u64 {
        let added_us = self.written_us.get() + self.read_us + self.offered_us;
        ORIGIN_US + self.inner.now_us() + added_us
    }

    fn admitted(&mut self, token: u64, call: Call, key: u64) -> Admission {
        self.spend();
        // The clock a driver reads ahead of this call; the offer's own time stands behind it.
        let called_us = self.clock_us();
        self.offered_us += self.offer_us;
        let now_us = self.inner.now_us();
        if self.busy_us.contains(&now_us) {
            self.busy.push((now_us, call, key));
            return Admission::Busy;
        }
        let place = self.places.entry((call, key)).or_default();
        let named = Named {
            call,
            key,
            place: *place,
        };
        *place += 1;
        // A token names one request among those the stand-in has yet to decide and those whose
        // decisions the rig holds back.
        let held = self.held.iter().any(|(_, one)| one.token == token);
        let shared = self.named.insert(token, (named, called_us));
        let shared = shared.is_some() || held;
        assert!(!shared, "two requests in flight share token {token}");
        let flying = self.named.len() + self.held.len();
        self.admissions.push((call, key, flying));
        Admission::Admitted
    }
}

/// A samples writer that takes time: each line adds one microsecond to the clock of the rig it
/// was made for, at its line feed and whatever writes the driver cuts the line into, so the
/// sample clock moves while the driver writes a line.
pub(super) struct Slow {
    pub(super) out: Vec<u8>,
    /// The microseconds the writer had added to the clock where it took the first byte of each
    /// line.
    pub(super) line_starts_us: Vec<u64>,
    written_us: Rc<Cell<u64>>,
}

impl Write for Slow {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // A byte opens a line where it is the file's first or stands behind a line feed, in this
        // write or the one ahead of it.
        let mut ahead = self.out.last().copied().unwrap_or(b'\n');
        for byte in bytes {
            if ahead == b'\n' {
                self.line_starts_us.push(self.written_us.get());
            }
            if *byte == b'\n' {
                self.written_us.set(self.written_us.get() + 1);
            }
            ahead = *byte;
        }
        self.out.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Client for Rig {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        let admission = self.admitted(token, Call::Get, key);
        if admission == Admission::Admitted {
            self.gets.push((self.inner.now_us(), key));
            assert_eq!(self.inner.get(token, key), Admission::Admitted);
        }
        admission
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        let admission = self.admitted(token, Call::Put, key);
        if admission == Admission::Admitted {
            self.puts.push((key, metadata.to_vec(), body.to_vec()));
            let stand_in = self.inner.put(token, key, metadata, body);
            assert_eq!(stand_in, Admission::Admitted);
        }
        admission
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.spend();
        let flying = self.named.len() + self.held.len();
        self.turns.push((self.inner.now_us(), flying));
        let mut fresh = Vec::new();
        self.inner.poll(&mut fresh);
        while self.long_us.contains(&self.inner.now_us()) {
            self.inner.poll(&mut fresh);
        }
        if self.reversed {
            fresh.reverse();
        }
        self.turn_ends.push(self.clock_us() - ORIGIN_US);
        for mut one in fresh {
            let request = self.named.remove(&one.token);
            let (request, admitted_us) = request.expect("the stand-in decides a request in flight");
            one.owner = owner(request.key);
            one.engine_us = engine(request.key).map(|behind| admitted_us + behind);
            // Each change a case names for the request applies, in the order the case gave them.
            let changes = self.changes.iter().filter(|(named, _)| *named == request);
            let changes: Vec<&Change> = changes.map(|(_, change)| change).collect();
            self.changed += usize::from(!changes.is_empty());
            let mut hold = None;
            for change in &changes {
                match (change, &mut one.decision) {
                    (Change::To(to), decision) => *decision = to.clone(),
                    (Change::Engine(at_us), _) => one.engine_us = Some(*at_us),
                    (Change::Hold(turns), _) => hold = Some(*turns),
                    (Change::Flip(at), Decision::Hit { metadata, body }) => {
                        if *at < metadata.len() {
                            metadata[*at] ^= 1;
                        } else {
                            body[*at - metadata.len()] ^= 1;
                        }
                    }
                    (Change::Short, Decision::Hit { body, .. }) => drop(body.pop()),
                    (Change::Long, Decision::Hit { body, .. }) => body.push(0),
                    (Change::ShortMetadata, Decision::Hit { metadata, .. }) => {
                        assert!(metadata.pop().is_some(), "the hit holds metadata");
                    }
                    (Change::LongMetadata, Decision::Hit { metadata, body }) => {
                        metadata.push(body[0]);
                    }
                    (Change::SplitEarly, Decision::Hit { metadata, body }) => {
                        body.insert(0, metadata.pop().expect("the hit holds metadata"));
                    }
                    (Change::SplitLate, Decision::Hit { metadata, body }) => {
                        metadata.push(body.remove(0));
                    }
                    (Change::NoMetadata, Decision::Hit { metadata, .. }) => {
                        assert!(!metadata.is_empty(), "the hit holds metadata");
                        metadata.clear();
                    }
                    (Change::NoBody, Decision::Hit { body, .. }) => body.clear(),
                    (change, decision) => panic!("{change:?} meets {decision:?}"),
                }
            }
            if let Some(turns) = hold {
                self.held.push((turns, one));
                continue;
            }
            if !changes.is_empty() {
                self.changed_at = Some(self.calls);
            }
            decided.push(one);
        }
        // A decision the rig holds back is handed over where its count of turns has passed.
        let (due, held): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(turns, _)| *turns == 0);
        let held = held.into_iter().map(|(turns, one)| (turns - 1, one));
        self.held = held.collect();
        decided.extend(due.into_iter().map(|(_, one)| one));
    }

    fn members(&self) -> BTreeMap<String, u64> {
        let second = self.member.iter().map(|name| (name.clone(), 7));
        second.chain([(MEMBER.0.to_owned(), MEMBER.1)]).collect()
    }

    /// Counts the read against [`CALLS`].
    fn now_us(&self) -> u64 {
        self.reads.set(self.reads.get() + 1);
        self.bounded();
        self.clock_us()
    }

    fn unix_us(&self) -> u64 {
        UNIX_US
    }

    /// The rig answers from its own records, so each answer is another: the port's first count
    /// is the turns it has taken and its second the calls it has admitted; its third is missing
    /// by itself; its fourth falls from one read to the next, as a count that was reset does;
    /// and the last two are 0. Of its own counters it names the calls it answered `busy` as its
    /// retries, and one counter that it holds from its first turn on alone. It names the thread
    /// that turns its poll as [`Rig::runtime`] states it. The read takes [`Rig::bound_us`] on
    /// the rig's clock.
    fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
        let at_us = self.clock_us();
        self.read_us += self.bound_us;
        let (turns, reads) = (self.turns.len() as u64, self.bounds.len() as u64);
        let falling = 1_000 - reads;
        let mut handle = BTreeMap::from([("fetch.get_retries".to_owned(), self.busy.len() as u64)]);
        if turns > 0 {
            handle.insert("turns".to_owned(), turns);
        }
        let poll = match self.runtime {
            None => Poll::Driver,
            Some(first) => Poll::Runtime(Readings {
                turns: first.map(|first| first + reads),
                cpu_us: self.timed.map(|(first, _)| first + CPU_STEP_US * reads),
                longest_us: self.timed.map(|(_, first)| first + reads),
            }),
        };
        let counters = Counters {
            port: Port {
                bw_in_allowance_exceeded: Some(turns),
                bw_out_allowance_exceeded: Some(self.admissions.len() as u64),
                pps_allowance_exceeded: None,
                conntrack_allowance_exceeded: Some(falling),
                linklocal_allowance_exceeded: Some(0),
                rx_missed_frames: Some(0),
            },
            handle,
            poll,
        };
        self.bounds.push((phase, bound, at_us, counters.clone()));
        counters
    }

    /// Names the rig as what asks the run to stop once it has taken the turns of [`Rig::asks`].
    fn asked_to_stop(&self) -> Option<&'static str> {
        let asks = self.asks.is_some_and(|turns| self.turns.len() >= turns);
        asks.then_some("the rig")
    }
}

/// One row of a samples file, with its line.
#[derive(Debug, PartialEq)]
pub(super) struct Sample {
    pub(super) intended_us: u64,
    pub(super) start_us: u64,
    pub(super) end_us: u64,
    pub(super) op: String,
    pub(super) key: u64,
    pub(super) bytes: u64,
    pub(super) outcome: String,
    pub(super) compared: Option<u64>,
    pub(super) attempted_us: u64,
    pub(super) owner: Option<u64>,
    pub(super) order: u64,
    pub(super) in_flight: u64,
    pub(super) engine_us: Option<u64>,
    pub(super) line: String,
}

/// One phase of a samples file; `end_us` is `None` where the file holds no closing line for it.
pub(super) struct Span {
    pub(super) name: String,
    pub(super) begin_us: u64,
    pub(super) end_us: Option<u64>,
    pub(super) rows: Vec<Sample>,
}

/// The six counts of `port` in the order a phase line states them.
pub(super) fn listed(port: &Port) -> Vec<Option<u64>> {
    vec![
        port.bw_in_allowance_exceeded,
        port.bw_out_allowance_exceeded,
        port.pps_allowance_exceeded,
        port.conntrack_allowance_exceeded,
        port.linklocal_allowance_exceeded,
        port.rx_missed_frames,
    ]
}

/// One opening or closing line of a samples file, the read-back's among them: its word,
/// whether it closes, its stamp, the six counts of the port, the client's own counters and the
/// count of the poll's turns, the polling thread's CPU time and its longest turn, each where
/// the line states one.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Edge {
    pub(super) phase: String,
    pub(super) closes: bool,
    pub(super) stamp_us: u64,
    pub(super) port: Vec<Option<u64>>,
    pub(super) handle: BTreeMap<String, u64>,
    pub(super) poll_turns: Option<u64>,
    pub(super) poll_cpu_us: Option<u64>,
    pub(super) poll_longest_us: Option<u64>,
}

/// A samples file: its lines, its phases and its opening and closing lines. The first line is
/// the header, and every other line but a last line is a row or opens or closes a phase or the
/// read-back; a phase opens only where none stands open, and the read-back's two lines stand next
/// to each other behind the steady phase. A `closed` or a `failed` line, where
/// the file holds one, is its last line: a run that stopped on its client's interface, at its
/// budget or at a write leaves neither. A `closed` line stands behind the three phases of rows,
/// each with its end, and the read-back's two lines. An opening or closing line holds its word,
/// its stamp, `counters`, `handle_counters` and, behind those and in this order, each or not
/// at all, `poll_turns`, `poll_cpu_us` and, on a closing line alone, `poll_longest_us`.
pub(super) struct File {
    pub(super) lines: Vec<String>,
    pub(super) spans: Vec<Span>,
    pub(super) edges: Vec<Edge>,
}

impl File {
    pub(super) fn read(text: &str) -> File {
        assert!(text.ends_with('\n'), "the file ends with a line feed");
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let mut spans: Vec<Span> = Vec::new();
        let mut edges: Vec<Edge> = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            let value = parse(line.as_bytes()).expect("a samples line is JSON");
            if at == 0 {
                assert!(member(&value, "form").is_some(), "{line} is no header");
            } else if let Value::Array(row) = &value {
                assert_eq!(row.len(), 13, "{line}");
                let span = spans.last_mut().expect("a row stands in a phase");
                assert_eq!(span.end_us, None, "a row stands in an open phase");
                span.rows.push(Sample {
                    intended_us: whole(&row[0]),
                    start_us: whole(&row[1]),
                    end_us: whole(&row[2]),
                    op: string(&row[3]),
                    key: whole(&row[4]),
                    bytes: whole(&row[5]),
                    outcome: string(&row[6]),
                    compared: or_null(&row[7]),
                    attempted_us: whole(&row[8]),
                    owner: or_null(&row[9]),
                    order: whole(&row[10]),
                    in_flight: whole(&row[11]),
                    engine_us: or_null(&row[12]),
                    line: line.clone(),
                });
            } else if let Some(name) = member(&value, "phase") {
                let Value::Object(members) = &value else {
                    panic!("{line} is no object");
                };
                let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
                let closes = names[1] == "end_us";
                let stamp = if closes { "end_us" } else { "begin_us" };
                assert_eq!(names[..4], ["phase", stamp, "counters", "handle_counters"]);
                // The thread's readings stand behind the four in one order, each once or not
                // at all, and an opening line states no longest turn.
                let polled = ["poll_turns", "poll_cpu_us", "poll_longest_us"];
                let places = names[4..].iter().map(|name| {
                    let place = polled.iter().position(|polled| polled == name);
                    place.unwrap_or_else(|| panic!("{line} holds the member {name}"))
                });
                let places: Vec<usize> = places.collect();
                assert!(places.windows(2).all(|pair| pair[0] < pair[1]), "{line}");
                assert!(closes || !places.contains(&2), "{line}");
                let reading = |place: usize| {
                    let at = places.iter().position(|held| *held == place);
                    at.map(|at| whole(&members[4 + at].1))
                };
                let (Value::Array(port), Value::Object(handle)) = (&members[2].1, &members[3].1)
                else {
                    panic!("{line} states no counters");
                };
                let handle = handle.iter();
                // A phase opens only where none stands open, the read-back among the phases.
                let read_back = edges.last().filter(|edge| edge.phase == "read_back");
                let opened = read_back.is_some_and(|edge| !edge.closes);
                let open = opened || spans.last().is_some_and(|span| span.end_us.is_none());
                assert!(closes || !open, "a phase opens over an open one: {line}");
                edges.push(Edge {
                    phase: string(name),
                    closes,
                    stamp_us: whole(&members[1].1),
                    port: port.iter().map(or_null).collect(),
                    handle: handle
                        .map(|(name, count)| (name.clone(), whole(count)))
                        .collect(),
                    poll_turns: reading(0),
                    poll_cpu_us: reading(1),
                    poll_longest_us: reading(2),
                });
                // The read-back's two lines open no phase of rows. They stand behind the steady
                // phase, and the closing line closes the read-back its opening line opened.
                if string(name) == "read_back" {
                    let steady = spans.last().is_some_and(|span| span.name == "steady");
                    assert!(steady && closes == opened, "{line} is out of its place");
                    continue;
                }
                match (member(&value, "begin_us"), member(&value, "end_us")) {
                    (Some(begin_us), None) => spans.push(Span {
                        name: string(name),
                        begin_us: whole(begin_us),
                        end_us: None,
                        rows: Vec::new(),
                    }),
                    (None, Some(end_us)) => {
                        let span = spans.last_mut().expect("a phase is open");
                        assert_eq!((&span.name, span.end_us), (&string(name), None), "{line}");
                        span.end_us = Some(whole(end_us));
                    }
                    _ => panic!("{line} is no phase line"),
                }
            } else {
                let closed = member(&value, "closed").is_some();
                let last = closed || member(&value, "failed").is_some();
                let last = last && at + 1 == lines.len();
                assert!(last, "line {at} is no line of a samples file there: {line}");
                if closed {
                    let phases = spans.iter();
                    let phases: Vec<(&str, bool)> = phases
                        .map(|span| (span.name.as_str(), span.end_us.is_some()))
                        .collect();
                    let ended = [("load", true), ("steady", true), ("saturation", true)];
                    assert_eq!(phases, ended, "the three phases a closed run ended");
                    let read_back = edges.iter().filter(|edge| edge.phase == "read_back");
                    let read_back: Vec<bool> = read_back.map(|edge| edge.closes).collect();
                    assert_eq!(read_back, [false, true], "a closed run's read-back");
                }
            }
        }
        File {
            lines,
            spans,
            edges,
        }
    }

    pub(super) fn span(&self, name: &str) -> &Span {
        let found = self.spans.iter().find(|span| span.name == name);
        found.unwrap_or_else(|| panic!("the file holds no phase {name}"))
    }

    /// The GET rows of the steady phase, in the file's order.
    pub(super) fn steady_gets(&self) -> Vec<&Sample> {
        let rows = self.span("steady").rows.iter();
        rows.filter(|row| row.op == "get").collect()
    }

    pub(super) fn last(&self) -> &str {
        self.lines.last().expect("the file holds a line")
    }

    /// The index among the file's lines of row `row` of `phase`.
    pub(super) fn line_of(&self, phase: &str, row: usize) -> usize {
        let opening = format!("{{\"phase\":\"{phase}\",\"begin_us\":");
        let opened = self
            .lines
            .iter()
            .position(|line| line.starts_with(&opening));
        opened.expect("the phase opens") + 1 + row
    }

    /// The closing line's `hits`, `compared_bytes`, `fills` and `read_back`.
    pub(super) fn closed(&self) -> [u64; 4] {
        let last = parse(self.last().as_bytes()).expect("the last line is JSON");
        let closed = member(&last, "closed").expect("the file closes");
        ["hits", "compared_bytes", "fills", "read_back"]
            .map(|name| whole(member(closed, name).expect("the closing line holds the count")))
    }
}

/// The run stopped at a hit of `key` in `phase` whose bytes differ from the key's content at
/// `offset`: no line closes the file, and its last line is the failed line of that hit.
pub(super) fn stops_at(file: &File, phase: &str, key: u64, offset: usize) {
    let closes = file
        .lines
        .iter()
        .any(|line| line.starts_with("{\"closed\""));
    assert!(
        !closes,
        "the file closes where a failed line of phase {phase} is due"
    );
    let failed = format!(
        "{{\"failed\":{{\"phase\":\"{phase}\",\"key\":{key},\"why\":\"differs\",\"offset\":{offset}}}}}"
    );
    assert_eq!(file.last(), failed);
}

/// The ways a returned object differs from the content of `asked`, each with the first offset at
/// which it differs. A class with metadata is held to a wrong byte in the metadata's place, a
/// wrong byte of the body, at its tenth byte or at its last where it is shorter, a metadata one
/// byte short over a whole body, the content split one byte early, and a metadata that comes
/// back with no byte ahead of a whole body; a class with none to a wrong first byte. Every class
/// is held to a wrong last byte of the body, a short body, a long body, a metadata one byte long
/// over a whole body, the content split one byte late, and a body that comes back with no byte
/// behind a whole metadata. Split early or late, the returned bytes are the content's in the
/// content's order and differ in both parts: split early, the metadata lacks its last byte and
/// the body holds a byte more, and split late the metadata holds a byte more and the body lacks
/// its first. The first offset is the metadata's, which is judged ahead of the body: the end of
/// the shorter of the returned metadata and the content's. So a metadata with no byte differs
/// at offset 0 and a body with no byte at the metadata's length.
pub(super) fn differences(asked: &Asked) -> Vec<(Change, usize)> {
    let (split, whole) = (asked.metadata, asked.metadata + asked.body);
    let own = match split {
        0 => vec![(Change::Flip(0), 0)],
        _ => {
            let body_at = split + 9.min(asked.body - 1);
            vec![
                (Change::Flip(1), 1),
                (Change::Flip(body_at), body_at),
                (Change::ShortMetadata, split - 1),
                (Change::SplitEarly, split - 1),
                (Change::NoMetadata, 0),
            ]
        }
    };
    let shared = [
        (Change::Flip(whole - 1), whole - 1),
        (Change::Short, whole - 1),
        (Change::Long, whole),
        (Change::LongMetadata, split),
        (Change::SplitLate, split),
        (Change::NoBody, split),
    ];
    own.into_iter().chain(shared).collect()
}

/// [`WORKLOAD`] at `rate` requests a second in the place of its [`RATE`].
pub(super) fn at_rate(rate: u64) -> String {
    let stated = format!("\"requests_per_second\": {RATE},");
    let found = WORKLOAD.split_once(&stated);
    let (ahead, behind) = found.expect("the workload states its requests a second");
    format!("{ahead}\"requests_per_second\": {rate},{behind}")
}

/// The rig's three records on the stand-in's clock, as [`Rig::on_the_stand_in_clock`] hands
/// them out: each call answered `busy`, each admitted GET and each turn, with the stand-in's
/// clock at it.
pub(super) struct OnTheStandInClock<'r> {
    pub(super) busy: &'r [(u64, Call, u64)],
    pub(super) gets: &'r [(u64, u64)],
    pub(super) turns: &'r [(u64, usize)],
}
