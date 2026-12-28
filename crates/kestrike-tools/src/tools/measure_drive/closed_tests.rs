//! The end of the closed loop, on the driver compiled a second time with a planted steady phase:
//! one closed loop of fills under a selector of the case's choosing. `closed.rs` and `driver.rs`
//! are loaded by `#[path]` as they stand, beside the siblings they name. The loop ends at the
//! first answer of none it gets with no request in flight and no fill kept, so a selector that
//! would take its none back is not asked again and no turn stands behind that none. While a fill
//! is kept the loop does not end and does not ask for the fill's place, whatever the selector
//! would answer for it. Behind a GET the client answered `busy`, with no request in flight, the
//! loop asks for that GET's place once more ahead of the turn and ends where it is given none.

use std::cell::Cell;
use std::collections::BTreeMap;

use super::support_tests::{Case, POPULATION};
use super::{Admission, Client, Decided, StandIn};
use super::{client, content, samples, span_tests, tape};

/// What the planted selector answers at each of its asks.
#[derive(Clone, Copy)]
enum Plant {
    /// None at the first ask and the phase's first request at the second: a selector that takes
    /// its none back.
    TakesBack,
    /// The phase's first request at the first ask and none at every later one.
    Once,
    /// The answers of `Once` to a loop of GETs, the saturation's, in the place of the fills.
    OnceAsAGet,
}

thread_local! {
    /// The selector of the case that runs on this thread.
    static PLANT: Cell<Plant> = const { Cell::new(Plant::Once) };
    /// The offers and turns the case's client has taken.
    static CALLS: Cell<usize> = const { Cell::new(0) };
    /// The asks the planted loop made of its selector, and the offers and turns the client took
    /// inside that loop.
    static SEEN: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

mod steady {
    use std::cell::Cell;
    use std::io::Write;

    use super::client::Client;
    use super::driver::{Run, Stop};
    use super::samples::{Phase, Row};
    use super::tape::Request;
    use super::{CALLS, PLANT, Plant, SEEN};

    impl<C: Client, W: Write> Run<'_, C, W> {
        /// The planted phase: one closed loop with one request in flight at the most, under
        /// the selector of the case, of fills or, for the plant that names them, of GETs.
        pub(super) fn steady(
            &mut self,
            requests: &[Request],
            _begin_us: u64,
            rows: &mut Vec<Option<Row>>,
        ) -> Result<(), Stop> {
            let (plant, before) = (PLANT.get(), CALLS.get());
            let asked = Cell::new(0_usize);
            let next = |_at: usize, _now_us: u64| {
                asked.set(asked.get() + 1);
                let gives = match plant {
                    Plant::TakesBack => asked.get() == 2,
                    Plant::Once | Plant::OnceAsAGet => asked.get() == 1,
                };
                gives.then(|| &requests[0])
            };
            let phase = match plant {
                Plant::TakesBack | Plant::Once => Phase::Load,
                Plant::OnceAsAGet => Phase::Saturation,
            };
            let ended = self.closed(phase, 1, next, rows);
            SEEN.set(Some((asked.get(), CALLS.get() - before)));
            ended
        }
    }
}

#[allow(clippy::duplicate_mod)]
#[path = "closed.rs"]
mod closed;
#[allow(clippy::duplicate_mod)]
#[path = "driver.rs"]
mod driver;

/// The fills of the load of the cases' workload, each admitted at its first offer.
const LOADED: usize = POPULATION as usize;

/// The stand-in behind a count of the driver's offers and turns. Where `busy` is set it answers
/// the first PUT behind the load `busy`, and it records the key, the metadata and the body of
/// each PUT behind the load, the two parts apart. Where `busy_get` is set it answers the run's
/// first GET `busy`.
#[derive(Default)]
struct Counting {
    inner: StandIn,
    busy: bool,
    busy_get: bool,
    puts: usize,
    offered: Vec<(u64, Vec<u8>, Vec<u8>)>,
}

fn called() {
    CALLS.set(CALLS.get() + 1);
}

impl Client for Counting {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        called();
        if std::mem::take(&mut self.busy_get) {
            return Admission::Busy;
        }
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        called();
        self.puts += 1;
        if self.puts > LOADED {
            self.offered.push((key, metadata.to_vec(), body.to_vec()));
        }
        if self.busy && self.puts == LOADED + 1 {
            return Admission::Busy;
        }
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        called();
        self.inner.poll(decided);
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

#[test]
fn the_closed_loop_ends_at_its_first_none_with_nothing_in_flight_and_asks_no_second_time() {
    PLANT.set(Plant::TakesBack);
    let tape = span_tests::tape();
    let mut client = Counting::default();
    let ended = driver::drive(&mut client, &tape, false, None, &mut Vec::new());
    assert!(ended.is_ok(), "{ended:?}");
    // One selection, and neither an offer nor a turn of the client behind its none: a second
    // ask would have been given the request, and the loop would have taken a turn for it.
    assert_eq!(SEEN.get(), Some((1, 0)), "the asks and the client's calls");
    assert!(client.offered.is_empty(), "{:?}", client.offered);
}

#[test]
fn the_closed_loop_keeps_a_fill_answered_busy_though_the_selector_gives_none_for_its_place() {
    PLANT.set(Plant::Once);
    let tape = span_tests::tape();
    // The first steady request, by the tape's rows as the cases' own reader takes them.
    let first = Case::new().steady[0];
    let mut client = Counting {
        busy: true,
        ..Counting::default()
    };
    let mut out = Vec::new();
    let ended = driver::drive(&mut client, &tape, false, None, &mut out);
    assert!(ended.is_ok(), "{ended:?}");
    // The fill is offered a second time, as it stood, and the client admits it.
    let offer = first.put();
    assert_eq!(client.offered, [offer.clone(), offer], "both offers");
    // The selector is asked for the fill's place once and for the place behind it once. The
    // client takes the offer it answers `busy`, a turn, the offer it admits and the turn that
    // decides it.
    assert_eq!(SEEN.get(), Some((2, 4)), "the asks and the client's calls");
    // The planted phase holds the fill's row, acknowledged.
    let text = String::from_utf8(out).expect("the samples file is UTF-8");
    let mut lines = text
        .lines()
        .skip_while(|line| !line.starts_with("{\"phase\":\"steady\""));
    let row = lines.nth(1).expect("the planted phase holds a row");
    let named = format!(",\"fill\",{},", first.key);
    assert!(row.contains(&named) && row.contains("\"acked\""), "{row}");
}

/// A GET the client answers `busy` is kept by no one: with no request in flight the loop asks
/// the selector for that GET's place once more, ahead of any turn, and ends where it is given
/// none, as the saturation's selector gives once its span has passed. The client takes the
/// one offer it answers `busy` and no turn behind it, and the planted phase holds no row. A
/// loop that ends only at a none it is given in its pass of offers takes a turn first and
/// closes its phase one turn later.
#[test]
fn the_closed_loop_ends_behind_a_busy_get_whose_place_the_selector_gives_none_for_with_no_turn() {
    PLANT.set(Plant::OnceAsAGet);
    let tape = span_tests::tape();
    let mut client = Counting {
        busy_get: true,
        ..Counting::default()
    };
    let mut out = Vec::new();
    let ended = driver::drive(&mut client, &tape, false, None, &mut out);
    assert!(ended.is_ok(), "{ended:?}");
    assert!(!client.busy_get, "the client answered the GET busy");
    assert_eq!(SEEN.get(), Some((2, 1)), "the asks and the client's calls");
    let text = String::from_utf8(out).expect("the samples file is UTF-8");
    let mut lines = text
        .lines()
        .skip_while(|line| !line.starts_with("{\"phase\":\"steady\""));
    let closing = lines.nth(1).expect("the planted phase closes");
    let ends = "{\"phase\":\"steady\",\"end_us\":";
    assert!(closing.starts_with(ends), "{closing}");
}
