//! A run over keys that an earlier run left in its client's store. The stand-in keeps its store
//! in its own value, so a second run on one stand-in reads the objects of the first: each key the
//! tape plans as new hits, the steady phase fills nothing, nothing is read back, and the file
//! closes all the same. On a fresh store each of those keys is filled and read back once, and a
//! client that maps each run's keys into a range of its own gives the second run what the first
//! one had, so the difference is the retained keys' alone. The tape and the driver are those of
//! the other cases.

use std::collections::BTreeMap;

use super::support_tests::{Case, File, POPULATION};
use super::{Admission, Client, Decided, StandIn, drive};

/// The stand-in behind a client that adds `base` to each key it is asked for, so the runs under
/// two bases share no key of its store, and that records the key of each GET as it was asked.
#[derive(Default)]
struct Ranged {
    inner: StandIn,
    base: u64,
    gets: Vec<u64>,
}

impl Client for Ranged {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.gets.push(key);
        self.inner.get(token, self.base + key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.inner.put(token, self.base + key, metadata, body)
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

/// The steady requests of the cases' tape that name a new key, a key above the load's. The
/// tape names each new key once.
fn new_keys(case: &Case) -> usize {
    let new = case.steady.iter().filter(|asked| asked.key >= POPULATION);
    let new = new.count();
    assert!(new > 0, "the tape names new keys");
    new
}

/// Runs the driver on `client` over the cases' tape, in the key range of `base`, and returns
/// the file of the run, which closes, with what the run did with the tape's new keys: the GETs
/// of them the client was asked, the steady fills it acknowledged, and the closing line's count
/// of read-backs.
fn runs(case: &Case, client: &mut Ranged, base: u64) -> (File, [usize; 3]) {
    (client.base, client.gets) = (base, Vec::new());
    let mut out = Vec::new();
    let ended = drive(client, &case.tape, false, None, &mut out);
    assert!(ended.is_ok(), "the run closes: {ended:?}");
    let file = File::read(&String::from_utf8(out).expect("the samples file is UTF-8"));
    assert!(file.last().starts_with("{\"closed\":"), "{}", file.last());
    let asked = client.gets.iter().filter(|key| **key >= POPULATION);
    let rows = file.span("steady").rows.iter();
    let fills = rows.filter(|row| row.op == "fill" && row.outcome == "acked");
    let counts = [asked.count(), fills.count(), file.closed()[3] as usize];
    (file, counts)
}

/// On a fresh store the client is asked each new key twice, at the steady GET that misses and
/// at its read-back, and acknowledges one steady fill for it. The second run reads the store
/// the first one left: the client is asked each new key once, each steady request hits, so
/// the phase holds one GET row for each request and no fill, and the closing line counts the
/// load's fills alone and no read-back. A driver that fills a key its tape plans as new
/// whatever the GET of that key returned fills and reads back as many keys as the first run.
#[test]
fn a_second_run_on_the_store_of_a_first_fills_no_steady_key_reads_none_back_and_closes() {
    let case = Case::new();
    let new = new_keys(&case);
    let mut client = Ranged::default();
    let (_, fresh) = runs(&case, &mut client, 0);
    assert_eq!(fresh, [2 * new, new, new], "a fresh store");
    let (second, retained) = runs(&case, &mut client, 0);
    assert_eq!(retained, [new, 0, 0], "the store of the first run");
    let steady = &second.span("steady").rows;
    assert_eq!(steady.len(), case.steady.len(), "one row for each request");
    for row in steady {
        let ended = (row.op.as_str(), row.outcome.as_str());
        assert_eq!(ended, ("get", "hit"), "{}", row.line);
    }
    assert_eq!(second.closed()[2], case.load.len() as u64);
}

/// The second run stands in a key range of its own on the store the first one left: the
/// client is asked what the first run asked, and the file is the first run's, line for line,
/// on a sample clock that reads 0 as the run starts.
#[test]
fn a_second_run_in_a_key_range_of_its_own_fills_and_reads_back_as_the_first_did() {
    let case = Case::new();
    let new = new_keys(&case);
    let mut client = Ranged::default();
    let (first, fresh) = runs(&case, &mut client, 0);
    assert_eq!(fresh, [2 * new, new, new], "a fresh store");
    let asked = std::mem::take(&mut client.gets);
    // A base above every key of the tape.
    let (second, ranged) = runs(&case, &mut client, 1 << 32);
    assert_eq!(ranged, fresh, "a range of its own");
    assert_eq!((client.gets, second.lines), (asked, first.lines));
}
