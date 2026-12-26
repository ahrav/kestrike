//! The driver compiled a second time with a planted steady phase: one fill through the closed
//! loop, whose selector gives another request when it is asked again for the same place once the
//! clock has moved. `closed.rs` and `driver.rs` are loaded by `#[path]` as they stand, beside the
//! siblings they name. A fill the client answered `busy` is offered again as the request and the
//! content of its first offer, whatever the selector would give then.

use std::collections::BTreeMap;

use super::support_tests::{Case, POPULATION};
use super::{Admission, Client, Decided, StandIn};
use super::{client, content, samples, span_tests, tape};

mod steady {
    use std::io::Write;

    use super::client::Client;
    use super::driver::{Run, Stop};
    use super::samples::{Phase, Row};
    use super::tape::Request;

    impl<C: Client, W: Write> Run<'_, C, W> {
        /// The planted phase: the fill of the first request at the phase's begin, and of the
        /// second where the loop asks for the same place behind a turn.
        pub(super) fn steady(
            &mut self,
            requests: &[Request],
            begin_us: u64,
            rows: &mut Vec<Option<Row>>,
        ) -> Result<(), Stop> {
            let moved = |at: usize, now_us: u64| {
                let turned = usize::from(now_us > begin_us);
                (at == 0).then(|| &requests[turned])
            };
            self.closed(Phase::Load, 1, moved, rows)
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

/// The stand-in behind a client that answers the first PUT behind the load `busy`, and records
/// the key, the metadata and the body of each PUT behind the load, the two parts apart.
#[derive(Default)]
struct Once {
    inner: StandIn,
    puts: usize,
    offered: Vec<(u64, Vec<u8>, Vec<u8>)>,
}

impl Client for Once {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.puts += 1;
        if self.puts > LOADED {
            self.offered.push((key, metadata.to_vec(), body.to_vec()));
        }
        if self.puts == LOADED + 1 {
            return Admission::Busy;
        }
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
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
fn a_fill_answered_busy_is_offered_again_with_the_request_and_the_content_of_its_first_offer() {
    let tape = span_tests::tape();
    // The first two steady requests, by the tape's rows as the cases' own reader takes them.
    let steady = Case::new().steady;
    let (first, second) = (steady[0], steady[1]);
    assert_ne!(
        first.key, second.key,
        "the selector's two answers name two keys"
    );
    let mut client = Once::default();
    let mut out = Vec::new();
    let ended = driver::drive(&mut client, &tape, false, None, &mut out);
    assert!(ended.is_ok(), "{ended:?}");
    // Each offer is the PUT of the first request: its key, and the key's content cut into a
    // metadata and a body of the sizes of the request's class.
    let offer = first.put();
    assert_eq!(client.offered, [offer.clone(), offer], "both offers");
    // The row of the fill names the request that was offered, not the selector's later answer.
    let text = String::from_utf8(out).expect("the samples file is UTF-8");
    let mut rows = text
        .lines()
        .skip_while(|line| !line.starts_with("{\"phase\":\"steady\""));
    let row = rows.nth(1).expect("the planted phase holds a row");
    let named = format!(",\"fill\",{},", first.key);
    assert!(row.contains(&named), "{row}");
}
