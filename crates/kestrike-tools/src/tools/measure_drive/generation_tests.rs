//! The driver compiled a second time beside a `content` that records what it generates.
//! `closed.rs`, `driver.rs` and `steady.rs` are loaded by `#[path]` as they stand, the way a program
//! outside this crate compiles the driver's own files, beside the siblings they name. The sibling
//! `content` is the crate's own behind a record of each key it generates, so a case counts the
//! generations of a fill's content: one for a fill, at its first offer and behind the offer of an
//! older call that waits, however many turns the
//! fill waits for its admission and whatever hits the driver compares meanwhile. The generator of a
//! case can take time on the clock the driver reads, and a PUT of the case's client can take
//! time behind the client's record of its entry, so a case holds a fill's `attempted_us` to the
//! clock at the entry of its first call and its `start_us` to the clock at the entry of the call
//! the client admits, each behind the generation of its content, a request's `end_us` to the clock
//! behind the turn that handed its decision over, a load fill's `intended_us` to its
//! `start_us`, and a
//! request that comes due while a
//! fill's content is generated to a first offer ahead of the next turn. One case runs a client
//! whose PUT takes time inside its call: a steady fill's row shows the generation behind its
//! miss's end and holds the client's time inside its own span.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ops::Range;

use super::support_tests::{CALLS, Call, Case, File, POPULATION, Sample};
use super::{Admission, Client, Decided, Decision, StandIn, TURN_US};
use super::{client, samples, span_tests, tape};

/// What the driver of this thread did with content, in its order: each content it generated,
/// by its key and the capacity of the buffer the driver handed the generator for it, the key of
/// each GET it offered, the key of each PUT of a new key it offered, and that key again where
/// the client admitted the PUT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Generated(u64, usize),
    Get(u64),
    Put(u64),
    Admitted(u64),
}

thread_local! {
    static TRACE: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    /// The microseconds the generator of this thread takes for one content, and the first key
    /// whose content takes it that time: the content of a key below it takes none. The clock of
    /// a [`Timed`] client holds that time for each such content of the trace.
    static COST: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

mod content {
    pub(super) use super::super::content::difference;
    use super::{Event, TRACE};

    /// The crate's generator behind a record of the key and of the buffer it was handed.
    pub(super) fn fill(out: &mut Vec<u8>, key: u64, bytes: usize) {
        TRACE.with_borrow_mut(|trace| trace.push(Event::Generated(key, out.capacity())));
        super::super::content::fill(out, key, bytes);
    }
}

#[allow(clippy::duplicate_mod)]
#[path = "closed.rs"]
mod closed;
#[allow(clippy::duplicate_mod)]
#[path = "driver.rs"]
mod driver;
#[allow(clippy::duplicate_mod)]
#[path = "steady.rs"]
mod steady;

/// The count of contents the driver has generated for the keys `of` takes.
fn generated(of: impl Fn(u64) -> bool) -> usize {
    let counted = |event: &&Event| matches!(event, Event::Generated(key, _) if of(*key));
    TRACE.with_borrow(|trace| trace.iter().filter(counted).count())
}

/// The microseconds the generator of this thread has taken: its cost for each content of the
/// trace whose key takes it time.
fn generated_us() -> u64 {
    let (cost_us, from) = COST.get();
    generated(|key| key >= from) as u64 * cost_us
}

/// Whether `key` is new: a key from the load's count on, whose GET misses until its fill is
/// published and whose PUT is a steady fill.
fn new(key: u64) -> bool {
    key >= POPULATION
}

/// The place in `trace` of the admission of the PUT of the new key `key`. An offer the client
/// answered `busy` is no admission.
fn admitted(trace: &[Event], key: u64) -> usize {
    let admission = trace
        .iter()
        .position(|event| *event == Event::Admitted(key));
    admission.expect("the fill's admission")
}

/// The place in `trace` of the generation of the fill of the new key `key`, the key's first
/// content of the run, and the capacity of the buffer the generator was handed for it.
fn handed(trace: &[Event], key: u64) -> (usize, usize) {
    let fills = trace
        .iter()
        .enumerate()
        .filter_map(|(at, event)| match event {
            Event::Generated(named, capacity) if *named == key => Some((at, *capacity)),
            _ => None,
        });
    fills.min().expect("the key's fill")
}

/// The bytes the generator writes for the content of the new key `key`: the key's metadata and
/// body, rounded up to a word of eight bytes.
fn words(key: u64) -> usize {
    let tape = span_tests::tape();
    let named = tape.steady().iter().find(|request| request.key == key);
    let request = named.expect("the steady phase reads the key");
    (request.metadata() + request.body()).next_multiple_of(8)
}

/// The stand-in behind a client that holds fills back and makes one turn long.
#[derive(Default)]
struct Shut {
    inner: StandIn,
    /// The offers of the PUT of key 0, the load's first fill, that are answered `busy`.
    busy_load: usize,
    /// Each PUT of a new key is answered `busy` until the clock reads this, and again while it
    /// reads inside `shut_us`.
    open_us: u64,
    shut_us: Range<u64>,
    /// A turn that takes the clock into this span lasts until the span's end, so every request
    /// that comes due meanwhile is offered in one pass behind it.
    long_us: Range<u64>,
    /// Where this holds a reading, the first GET offered once the clock reads it or later is
    /// answered `busy`, so that GET waits a turn beside the calls behind it. `late` is its key.
    late_us: Option<u64>,
    late: Option<u64>,
    /// The misses handed over, and the most of them in one turn.
    misses: usize,
    together: usize,
    /// The PUTs of new keys answered `busy`, and the hits handed over while a fill waited.
    busy: usize,
    hits: usize,
    /// The contents generated for key 0 where its PUT was admitted.
    loaded: Option<usize>,
    /// The misses handed over and the contents generated for new keys, read in the first turn
    /// behind `open_us`: every fill that waited has been offered and admitted by then.
    opened: Option<(usize, usize)>,
}

impl Client for Shut {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        TRACE.with_borrow_mut(|trace| trace.push(Event::Get(key)));
        if self
            .late_us
            .is_some_and(|late_us| self.inner.now_us() >= late_us)
        {
            (self.late_us, self.late) = (None, Some(key));
            return Admission::Busy;
        }
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        if key == 0 && self.loaded.is_none() {
            if self.busy_load > 0 {
                self.busy_load -= 1;
                return Admission::Busy;
            }
            self.loaded = Some(generated(|key| key == 0));
        }
        if new(key) {
            TRACE.with_borrow_mut(|trace| trace.push(Event::Put(key)));
            let now_us = self.inner.now_us();
            if now_us < self.open_us || self.shut_us.contains(&now_us) {
                self.busy += 1;
                return Admission::Busy;
            }
            TRACE.with_borrow_mut(|trace| trace.push(Event::Admitted(key)));
        }
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        if self.inner.now_us() >= self.open_us && self.opened.is_none() {
            self.opened = Some((self.misses, generated(new)));
        }
        let before = decided.len();
        self.inner.poll(decided);
        while self.long_us.contains(&self.inner.now_us()) {
            self.inner.poll(decided);
        }
        let waits = self.misses > 0 && self.opened.is_none();
        let fresh = &decided[before..];
        let missed = |one: &&Decided| one.decision == Decision::Miss;
        let hit = |one: &&Decided| matches!(one.decision, Decision::Hit { .. });
        self.misses += fresh.iter().filter(missed).count();
        self.together = self.together.max(fresh.iter().filter(missed).count());
        self.hits += usize::from(waits) * fresh.iter().filter(hit).count();
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }
}

fn runs(mut client: Shut) -> (Shut, Vec<Event>) {
    TRACE.with_borrow_mut(Vec::clear);
    let ended = driver::drive(
        &mut client,
        &span_tests::tape(),
        false,
        None,
        &mut Vec::new(),
    );
    assert!(ended.is_ok(), "{ended:?}");
    (client, TRACE.take())
}

#[test]
fn a_fill_that_waits_for_admission_generates_its_content_once() {
    // The client answers the load's first PUT `busy` three times, and takes no fill of a new key
    // for three quarters of the steady phase's two seconds, so several fills wait at once while
    // the driver compares the hits of the requests between them.
    let (client, trace) = runs(Shut {
        busy_load: 3,
        open_us: 1_500_000,
        ..Shut::default()
    });
    assert_eq!(client.loaded, Some(1), "the load's fill generates once");
    let (waited, generated) = client
        .opened
        .expect("the client took the fills of new keys");
    let (busy, hits) = (client.busy, client.hits);
    assert!(waited >= 2, "{waited} fills waited at once");
    assert!(
        busy > waited && hits >= waited,
        "{busy} offers and {hits} hits"
    );
    assert_eq!(generated, waited, "a fill that waits generates once");
    // Each fill was admitted, whatever offers of it the client answered `busy`: the client
    // admitted the PUTs of the tape's new keys, each once and in the tape's order. A driver that
    // dropped a fill it had kept names fewer keys here, and its file closes all the same.
    let admitted = trace.iter().filter_map(|event| match event {
        Event::Admitted(key) => Some(*key),
        _ => None,
    });
    let admitted: Vec<u64> = admitted.collect();
    let steady = Case::new().steady;
    let fresh = steady.iter().map(|asked| asked.key).filter(|key| new(*key));
    assert_eq!(admitted, fresh.collect::<Vec<u64>>());
}

#[test]
fn each_fill_generates_its_content_at_its_own_first_offer() {
    // One turn lasts from a tenth of a second to 1.2 seconds, so the misses of the requests that
    // came due meanwhile reach the driver in one turn, and the client admits each fill at once.
    // The client answers the first GET behind that turn `busy`.
    let (client, trace) = runs(Shut {
        long_us: 100_000..1_200_000,
        late_us: Some(1_200_000),
        ..Shut::default()
    });
    assert!(client.together >= 2, "{} misses in a turn", client.together);
    // Directly ahead of each PUT the driver generated that fill's content: a fill behind it in
    // the pass is generated behind this PUT, so one buffer serves them all.
    let offered = trace
        .windows(2)
        .filter(|pair| matches!(pair[1], Event::Put(_)));
    let offered: Vec<&[Event]> = offered.collect();
    assert!(offered.len() >= 2, "{offered:?}");
    for pair in offered {
        if let Event::Put(key) = pair[1] {
            assert!(
                matches!(pair[0], Event::Generated(ahead, _) if ahead == key),
                "{:?} ahead of the PUT of {key}",
                pair[0]
            );
        }
    }
    // The GET the client answered `busy` is older than each miss of the long turn and waits
    // beside their fills. The pass behind the turn that hands the misses over offers it ahead
    // of the generation of the first fill's content: a call that waits is offered ahead of the
    // generation of a younger fill's content.
    let late = client.late.expect("the client answered a GET busy");
    let (at, _) = handed(&trace, POPULATION);
    assert_eq!(trace[at - 1], Event::Get(late), "{:?}", &trace[..at]);
}

#[test]
fn a_fill_generated_into_a_shorter_spare_buffer_stands_in_exactly_its_content_s_words() {
    // The tape's first new keys miss at 0.53, 0.57, 0.73 and 0.87 seconds. The client takes no
    // fill of a new key until 0.65 seconds and each one at once from then on. The fills of the
    // first two wait together, the first with the load's buffer and the second with one of its
    // own, and are admitted in that order, so the second's buffer is the run's spare one as the
    // third fill is generated.
    let [first, second, third, fourth] =
        [POPULATION, POPULATION + 1, POPULATION + 2, POPULATION + 3];
    let (_, trace) = runs(Shut {
        open_us: 650_000,
        ..Shut::default()
    });
    let admitted = |key: u64| admitted(&trace, key);
    assert!(admitted(first) < admitted(second), "{trace:?}");
    assert!(admitted(second) < handed(&trace, third).0, "{trace:?}");
    // The generator is handed that buffer for the third fill, and it holds between half and all
    // of the words of the third fill's content.
    let (spare, need) = (words(second), words(third));
    assert!(spare < need && need < 2 * spare, "{spare} and {need}");
    assert_eq!(handed(&trace, third).1, spare, "the spare buffer");
    // The third fill's buffer holds exactly its content's words, where a vector's own growth
    // takes the spare one to twice its capacity. The client admits the third fill at once, so
    // the fourth, whose content is no longer, is generated into that buffer as it stands.
    assert!(words(fourth) <= need);
    assert_eq!(handed(&trace, fourth).1, need, "the third fill's buffer");
}

#[test]
fn the_run_keeps_one_spare_buffer_and_no_buffer_of_an_earlier_backlog() {
    // The tape's first new keys miss at 0.53, 0.57, 0.73 and 0.87 seconds. The client takes no
    // fill of a new key until 0.65 seconds, so the fills of the first two wait together and are
    // admitted together, and none again from 0.7 seconds to one second, so the next two wait
    // together as well.
    let first = [POPULATION, POPULATION + 1];
    let next = [POPULATION + 2, POPULATION + 3];
    let (client, trace) = runs(Shut {
        open_us: 650_000,
        shut_us: 700_000..1_000_000,
        ..Shut::default()
    });
    assert!(client.busy > 4, "{} offers answered busy", client.busy);
    let handed = |key: u64| handed(&trace, key);
    let admitted = |key: u64| admitted(&trace, key);
    // The fills of each pair wait together: the second is generated ahead of the first's
    // admission, so the run holds two contents at once and the client has taken neither.
    for [earlier, later] in [first, next] {
        let together = handed(later).0 < admitted(earlier);
        assert!(together, "{earlier} and {later} wait together: {trace:?}");
    }
    // Both fills of the first backlog were admitted ahead of the next two fills' generation.
    let ahead = first.iter().all(|key| admitted(*key) < handed(next[0]).0);
    assert!(ahead, "{trace:?}");
    // The first of the next two fills is generated into the run's one spare buffer. The second
    // is generated while the first waits with that buffer, so it is handed a buffer with no
    // allocation: the run kept no second buffer of the two it had admitted.
    assert!(handed(next[0]).1 > 0, "the spare buffer serves the first");
    assert_eq!(handed(next[1]).1, 0, "no kept buffer serves the second");
}

/// The stand-in on a clock the generator moves: it reads the stand-in's clock, the time the
/// generator of this thread has taken and the time its own PUTs have taken, and records the
/// clock at each PUT's entry and behind each turn. It answers the first `busy_fills` PUTs of
/// new keys `busy`, and a turn that takes its clock into `long_us` lasts until that span's
/// end.
#[derive(Default)]
struct Timed {
    inner: StandIn,
    /// Each PUT in the order of the calls: its key and the clock at the call's entry.
    puts: Vec<(u64, u64)>,
    /// The microseconds one PUT takes on this clock, behind the record of its entry and
    /// whatever the client answers it.
    put_us: u64,
    busy_fills: usize,
    long_us: Range<u64>,
    /// Each offer: the count of turns the client had taken, the call and its key.
    offers: Vec<(usize, Call, u64)>,
    turns: usize,
    /// Each decision handed over: its token and the clock behind the turn that handed it over.
    ends: Vec<(u64, u64)>,
}

impl Timed {
    /// Each offer of `call` for `key`, in the order of the offers: its pass, as the count of
    /// turns the client had taken, and its place among the client's offers.
    fn offered(&self, call: Call, key: u64) -> Vec<(usize, usize)> {
        let offers = self.offers.iter().enumerate();
        let named = offers.filter(|(_, (_, offered, of))| (*offered, *of) == (call, key));
        named.map(|(place, (pass, ..))| (*pass, place)).collect()
    }

    /// Holds the driver's offers and turns to [`CALLS`], the rig's own bound, so a driver that
    /// goes on offering or taking turns with no end fails its case there in place of hanging
    /// it. The longest run of these cases spends 5,977 of them on this client.
    fn bounded(&self) {
        let spent = self.offers.len() + self.turns;
        assert!(
            spent <= CALLS,
            "the driver has not ended its run in {CALLS} offers and turns"
        );
    }
}

impl Client for Timed {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.offers.push((self.turns, Call::Get, key));
        self.bounded();
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        let entered_us = self.now_us();
        self.puts.push((key, entered_us));
        self.offers.push((self.turns, Call::Put, key));
        self.bounded();
        if new(key) && self.busy_fills > 0 {
            self.busy_fills -= 1;
            return Admission::Busy;
        }
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.turns += 1;
        self.bounded();
        let before = decided.len();
        self.inner.poll(decided);
        while self.long_us.contains(&self.now_us()) {
            self.inner.poll(decided);
        }
        let now_us = self.now_us();
        let handed = decided[before..].iter();
        self.ends.extend(handed.map(|one| (one.token, now_us)));
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us() + generated_us() + self.put_us * self.puts.len() as u64
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }
}

#[test]
fn a_fill_s_stamps_are_read_behind_its_content_s_generation_ahead_of_its_call_and_behind_its_turn()
{
    // Each content the driver generates takes seven microseconds of the clock the driver reads,
    // and each PUT three, behind the client's record of its entry. The clock stands still
    // otherwise between two turns. The client answers the first PUT of a new key `busy`.
    TRACE.with_borrow_mut(Vec::clear);
    COST.set((7, 0));
    let mut client = Timed {
        put_us: 3,
        busy_fills: 1,
        ..Timed::default()
    };
    let mut out = Vec::new();
    let ended = driver::drive(&mut client, &span_tests::tape(), false, None, &mut out);
    assert!(ended.is_ok(), "{ended:?}");
    // The run's first call is the PUT of the load's first fill. No turn has moved the stand-in's
    // clock by then, so the clock the driver reads holds the generation of that fill's content
    // and nothing else.
    assert_eq!(client.puts[0], (0, 7), "the generator moved the clock");
    // Each fill row in the file's order: its key, its first offer and its admission.
    let text = String::from_utf8(out).expect("the samples file is UTF-8");
    let file = File::read(&text);
    let rows = file.spans.iter().flat_map(|span| &span.rows);
    let fills = rows.filter(|row| row.op == "fill");
    let fills: Vec<(u64, u64, u64)> = fills
        .map(|row| (row.key, row.attempted_us, row.start_us))
        .collect();
    // The sample clock is the client's, which read 0 as the run started, and the client admits
    // each PUT at its first offer, in the file's order, but the first PUT of a new key: a fill's
    // first offer and its admission are the clock at its call's entry, so the generation of its
    // content stands ahead of both stamps and the time the call takes behind both.
    let puts = client.puts.iter();
    let mut puts: Vec<(u64, u64, u64)> = puts.map(|(key, at_us)| (*key, *at_us, *at_us)).collect();
    // The fill the client answered `busy` is offered again in the next call of a PUT, which the
    // client admits: its first offer is the clock at the first of the two calls and its
    // admission the clock at the second.
    let busy = puts.iter().position(|(key, ..)| new(*key));
    let busy = busy.expect("the steady phase fills a new key");
    let (key, offered_us, _) = puts.remove(busy);
    let again = puts.get_mut(busy).filter(|put| put.0 == key);
    again.expect("the fill is offered again").1 = offered_us;
    assert_eq!(fills, puts);
    // A fill of the load is intended at its start, behind the generation of its content.
    for row in &file.span("load").rows {
        assert_eq!(row.intended_us, row.start_us, "{}", row.line);
    }
    // Each request ends at the client's clock behind the turn that handed its decision over,
    // a fill and a hit alike: a row's `order` is the token of its call. The comparison of a
    // hit takes the generator's time, and no request of a turn ends behind the comparison of
    // a hit that the same turn decided.
    for row in file.spans.iter().flat_map(|span| &span.rows) {
        let mut ends = client.ends.iter();
        let handed = ends.find(|(token, _)| *token == row.order);
        let handed_us = handed.map(|(_, at_us)| *at_us);
        assert_eq!(handed_us, Some(row.end_us), "{}", row.line);
    }
}

/// The microseconds a PUT of a [`Copied`] client takes inside its call.
const COPY_US: u64 = 11;

/// The stand-in on a clock that the generator and the client's own PUT move: a PUT takes
/// [`COPY_US`] of the clock inside its call, as a client does that copies the content it is
/// offered into a buffer of its own before it answers.
#[derive(Default)]
struct Copied {
    inner: StandIn,
    /// The time the PUTs of this client have taken so far.
    copied_us: u64,
}

impl Client for Copied {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.copied_us += COPY_US;
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.inner.poll(decided);
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us() + generated_us() + self.copied_us
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }
}

#[test]
fn a_steady_fill_s_row_shows_the_generation_behind_its_miss_and_holds_the_client_s_copy_inside_its_span()
 {
    // Each content the driver generates takes seven microseconds of the clock the driver reads,
    // and each PUT eleven inside the client's call; the clock stands still otherwise between two
    // turns, and a turn of the stand-in takes `TURN_US`.
    TRACE.with_borrow_mut(Vec::clear);
    COST.set((7, 0));
    let mut client = Copied::default();
    let mut out = Vec::new();
    let ended = driver::drive(&mut client, &span_tests::tape(), false, None, &mut out);
    assert!(ended.is_ok(), "{ended:?}");
    // The rows of the file in its order.
    let text = String::from_utf8(out).expect("the samples file is UTF-8");
    let file = File::read(&text);
    let rows: Vec<&Sample> = file.spans.iter().flat_map(|span| &span.rows).collect();
    let mut fills = 0;
    for pair in rows.windows(2) {
        let (miss, fill) = (pair[0], pair[1]);
        if fill.op != "fill" || !new(fill.key) {
            continue;
        }
        fills += 1;
        // A steady fill stands directly behind the miss of its key.
        assert_eq!(
            (miss.op.as_str(), miss.outcome.as_str(), miss.key),
            ("get", "miss", fill.key),
            "the row ahead of the fill of {}",
            fill.key
        );
        let read_us = miss.end_us;
        let (start_us, end_us, attempted_us) = (fill.start_us, fill.end_us, fill.attempted_us);
        // Shown by the file: the generation of the fill's content stands between the end of its
        // miss and its first offer, with the check of each hit that the miss's turn decided and
        // the offers ahead of the fill in the pass.
        assert!(
            attempted_us >= read_us + 7,
            "the fill of {} is first offered at {attempted_us}, its miss ended at {read_us}",
            fill.key
        );
        // The stand-in admits each PUT at its first offer.
        assert_eq!(start_us, attempted_us, "the fill of {}", fill.key);
        // Hidden by the file: the client's copy stands behind the fill's start, inside the span
        // that also holds the PUT's own time, here one turn.
        assert!(
            end_us - start_us >= TURN_US + COPY_US,
            "the fill of {} spans {start_us} to {end_us}",
            fill.key
        );
    }
    assert!(fills >= 2, "{fills} steady fills of new keys");
}

/// The time the generator takes for the content of a new key in the two cases below: longer
/// than the 33,333 microseconds between two steady requests of the cases' workload, so a request
/// comes due while the content of the fill ahead of it is generated.
const SLOW_US: u64 = 40_000;

/// Runs the driver on `client` with a generator that takes [`SLOW_US`] for the content of a new
/// key and no time for that of a loaded one. The client's clock moves by its turns and by
/// those generations alone, so two stamps the driver reads with neither between them are
/// equal.
fn slowly(mut client: Timed) -> (Timed, File) {
    TRACE.with_borrow_mut(Vec::clear);
    COST.set((SLOW_US, POPULATION));
    let mut out = Vec::new();
    let ended = driver::drive(&mut client, &span_tests::tape(), false, None, &mut out);
    assert!(ended.is_ok(), "{ended:?}");
    let text = String::from_utf8(out).expect("the samples file is UTF-8");
    (client, File::read(&text))
}

/// The first fill of the steady phase and the GET on the row behind it, the next steady
/// request, which came due while the fill's content was generated: the generation ended at the
/// fill's first offer, [`SLOW_US`] behind its start.
fn first_fill(file: &File) -> (&Sample, &Sample) {
    let rows = &file.span("steady").rows;
    let at = rows.iter().position(|row| row.op == "fill");
    let at = at.expect("the steady phase holds a fill");
    let (fill, next) = (&rows[at], &rows[at + 1]);
    assert_eq!(next.op, "get", "{}", next.line);
    let came_due = fill.attempted_us - SLOW_US + 1..=fill.attempted_us;
    assert!(came_due.contains(&next.intended_us), "{}", next.line);
    (fill, next)
}

/// A steady request that comes due while the pass generates a fill's content is first offered in
/// that pass, behind the fill's PUT and ahead of the turn: its first offer holds the reading
/// the fill's stamps hold, one turn ahead of the fill's end. A driver that scans once a pass
/// for the rows that came due offers it behind the turn, at the fill's end. Every GET that
/// came due inside the generation of a fill is first offered from that fill's first offer on
/// and ahead of its end, and the first offers of the GETs stand in the tape's order.
#[test]
fn a_request_that_comes_due_while_a_fill_is_generated_is_first_offered_ahead_of_the_turn() {
    let (client, file) = slowly(Timed::default());
    let (fill, next) = first_fill(&file);
    // The stand-in admits the fill at its first offer and decides it in the next turn.
    let stamps = (fill.attempted_us, fill.start_us, fill.end_us);
    let offered_us = fill.start_us;
    assert_eq!(stamps, (offered_us, offered_us, offered_us + TURN_US));
    let stamps = (next.attempted_us, next.start_us);
    assert_eq!(stamps, (offered_us, offered_us), "{}", next.line);
    // One pass offers both calls, the GET behind the PUT.
    let (put, get) = (Call::Put, Call::Get);
    let (filled, got) = (client.offered(put, fill.key), client.offered(get, next.key));
    let ((pass, put_at), (same, get_at)) = (filled[0], got[0]);
    assert_eq!(pass, same, "one pass offers both calls");
    assert!(put_at < get_at, "the GET is offered behind the pass's PUT");
    let rows = &file.span("steady").rows;
    let gets = || rows.iter().filter(|row| row.op == "get");
    let mut came_due = 0;
    for fill in rows.iter().filter(|row| row.op == "fill") {
        let generated_us = fill.attempted_us - SLOW_US + 1..=fill.attempted_us;
        for get in gets().filter(|get| generated_us.contains(&get.intended_us)) {
            came_due += 1;
            let offered = fill.attempted_us..fill.end_us;
            assert!(offered.contains(&get.attempted_us), "{}", get.line);
        }
    }
    assert!(came_due >= 2, "{came_due} requests came due meanwhile");
    let tried: Vec<u64> = gets().map(|get| get.attempted_us).collect();
    assert!(tried.is_sorted(), "{tried:?}");
}

/// The second reading of a pass offers the rows that came due meanwhile and no call the pass
/// has offered. The client answers the first fill's PUT `busy` once: that pass offers the PUT
/// once, and the request that came due while the fill's content was generated is still first
/// offered in it; the next pass offers the PUT again and the client admits it. A driver that
/// offered every waiting call at the second reading offers the PUT twice in its first pass,
/// where the client admits it.
#[test]
fn a_fill_answered_busy_is_offered_once_in_the_pass_that_offers_what_came_due_meanwhile() {
    let (client, file) = slowly(Timed {
        busy_fills: 1,
        ..Timed::default()
    });
    let (fill, next) = first_fill(&file);
    let offered_us = fill.attempted_us;
    assert_eq!(fill.start_us, offered_us + TURN_US, "{}", fill.line);
    let stamps = (next.attempted_us, next.start_us);
    assert_eq!(stamps, (offered_us, offered_us), "{}", next.line);
    let puts = client.offered(Call::Put, fill.key);
    let passes: Vec<usize> = puts.iter().map(|(pass, _)| *pass).collect();
    let [busy, admitted] = passes[..] else {
        panic!("the PUT is offered in the passes {passes:?}");
    };
    assert_eq!(admitted, busy + 1, "the next pass offers the PUT again");
    let got = client.offered(Call::Get, next.key);
    assert_eq!(got.first().map(|(pass, _)| *pass), Some(busy));
}

/// The rows that come due while a pass runs are offered behind every call that waited as the
/// pass began. The turn that decides the first miss lasts until behind the tape times of the
/// two requests behind it, so the next pass holds the miss's fill and those two GETs, and the
/// request behind them comes due while the fill's content is generated. That pass offers the
/// fill's PUT and then the three GETs, and the client is offered the steady phase's GETs in the
/// tape's order. A driver that read the clock behind each fill, and offered what had come due
/// there, offers the third GET ahead of the two that waited. The three offers hold one stamp
/// on this clock, so the file's first offers stand in order under either driver.
#[test]
fn a_request_that_comes_due_in_a_pass_is_offered_behind_every_call_that_waited_as_it_began() {
    let (_, clean) = slowly(Timed::default());
    let rows = &clean.span("steady").rows;
    let miss = rows.iter().find(|row| row.outcome == "miss");
    let miss = miss.expect("the steady phase holds a miss");
    // The long turn ends between the tape times of the second and the third request behind
    // the miss, which stand 66,667 microseconds behind the miss's at the most and 100,000,
    // and the generation of the fill's content carries the clock past the third's.
    let ends_us = miss.intended_us + 66_667 + 5_000;
    let (client, file) = slowly(Timed {
        long_us: miss.start_us + 1..ends_us,
        ..Timed::default()
    });
    // Of the three GETs behind the miss's fill, two were due as the generation of the fill's
    // content began and the third came due inside it, and the third reads another key than
    // the first, so the order of the client's GETs tells a third offered first.
    let rows = &file.span("steady").rows;
    let at = rows.iter().position(|row| row.op == "fill");
    let at = at.expect("the steady phase holds a fill");
    let (fill, behind) = (&rows[at], &rows[at + 1..]);
    let behind = behind.iter().filter(|row| row.op == "get").take(3);
    let behind: Vec<&Sample> = behind.collect();
    let began_us = fill.attempted_us - SLOW_US;
    let due_us = behind.iter().map(|get| get.intended_us);
    let waited: Vec<bool> = due_us.map(|due_us| due_us <= began_us).collect();
    assert_eq!(waited, [true, true, false], "{began_us}");
    assert!(
        behind[2].intended_us <= fill.attempted_us,
        "{}",
        behind[2].line
    );
    assert_ne!(behind[2].key, behind[0].key, "{}", behind[2].line);
    let (pass, _) = client.offered(Call::Put, miss.key)[0];
    let calls = client
        .offers
        .iter()
        .filter(|(offered, ..)| *offered == pass);
    let calls: Vec<Call> = calls.map(|(_, call, _)| *call).collect();
    assert_eq!(calls, [Call::Put, Call::Get, Call::Get, Call::Get]);
    let tape = span_tests::tape();
    let keys: Vec<u64> = tape.steady().iter().map(|request| request.key).collect();
    let gets = client
        .offers
        .iter()
        .filter(|(_, call, _)| *call == Call::Get);
    let gets: Vec<u64> = gets.map(|(.., key)| *key).take(keys.len()).collect();
    assert_eq!(gets, keys);
}
