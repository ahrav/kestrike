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

/// Runs the driver on `client` over the cases' tape and returns the file of the run, which
/// closes.
fn closes<C: Client>(case: &Case, client: &mut C) -> File {
    let mut out = Vec::new();
    let ended = drive(client, &case.tape, false, None, &mut out);
    assert!(ended.is_ok(), "the run closes: {ended:?}");
    let file = File::read(&String::from_utf8(out).expect("the samples file is UTF-8"));
    assert!(file.last().starts_with("{\"closed\":"), "{}", file.last());
    file
}

/// The count of new keys the tape's steady requests name: each stands above the load's keys.
fn new_keys(case: &Case) -> usize {
    let new = case.steady.iter().filter(|asked| asked.key >= POPULATION);
    new.count()
}

/// The steady fills the client acknowledged in the run of `file`, and the closing line's count
/// of read-backs.
fn filled(file: &File) -> (usize, u64) {
    let rows = file.span("steady").rows.iter();
    let fills = rows.filter(|row| row.op == "fill" && row.outcome == "acked");
    (fills.count(), file.closed()[3])
}

/// The stand-in behind a client that adds `base` to each key it is asked for, so the runs under
/// two bases share no key of its store.
struct Ranged {
    inner: StandIn,
    base: u64,
}

impl Client for Ranged {
    fn get(&mut self, token: u64, key: u64) -> Admission {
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

#[test]
fn a_run_on_a_fresh_store_fills_and_reads_back_each_new_key_of_its_tape() {
    let case = Case::new();
    let new = new_keys(&case);
    assert!(new > 0, "the tape names new keys");
    let file = closes(&case, &mut StandIn::default());
    assert_eq!(filled(&file), (new, new as u64));
}

/// The second run reads the store the first one left: each steady request hits, the keys the
/// tape plans as new among them, so the phase holds one GET row for each request and no fill,
/// and the closing line counts the load's fills alone and no read-back. A driver that fills a
/// key its tape plans as new whatever the GET of that key returned fills and reads back as
/// many keys as the first run.
#[test]
fn a_second_run_on_the_store_of_a_first_fills_no_steady_key_reads_none_back_and_closes() {
    let case = Case::new();
    let mut client = StandIn::default();
    let first = closes(&case, &mut client);
    assert_eq!(filled(&first).0, new_keys(&case));
    let second = closes(&case, &mut client);
    assert_eq!(filled(&second), (0, 0));
    let steady = &second.span("steady").rows;
    assert_eq!(steady.len(), case.steady.len(), "one row for each request");
    for row in steady {
        let ended = (row.op.as_str(), row.outcome.as_str());
        assert_eq!(ended, ("get", "hit"), "{}", row.line);
    }
    assert_eq!(second.closed()[2], case.load.len() as u64);
}

/// The second run stands in a key range of its own on the store the first one left, and its
/// file is the first run's, line for line: it fills and reads back each new key again, on a
/// sample clock that reads 0 as it starts.
#[test]
fn a_second_run_in_a_key_range_of_its_own_fills_and_reads_back_as_the_first_did() {
    let case = Case::new();
    let mut client = Ranged {
        inner: StandIn::default(),
        base: 0,
    };
    let first = closes(&case, &mut client);
    let new = new_keys(&case);
    assert_eq!(filled(&first), (new, new as u64));
    // A base above every key of the tape.
    client.base = 1 << 32;
    let second = closes(&case, &mut client);
    assert_eq!(second.lines, first.lines);
}
