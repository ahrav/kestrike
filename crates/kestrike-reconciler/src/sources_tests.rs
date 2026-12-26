use std::cell::Cell;
use std::rc::Rc;

use kestrike::failover::records::Namespace;
use kestrike::storage::store::dynamo::{Exchange, Fault};
use kestrike::storage::store::{Item, Version, Write};

use super::{Failed, Failures, Marks, Noted, STORE};

/// An exchange that reads ahead: it counts its calls and keeps `Fault::Transport` for the key `shard#2` and an
/// item for every other key, each taken by the next `get` of its key.
#[derive(Default)]
struct Ahead {
    kept: Vec<String>,
    calls: Vec<Vec<String>>,
    forgot: usize,
}

fn item() -> Item {
    Item {
        version: Version::FIRST,
        value: b"record".to_vec(),
    }
}

impl Exchange for Ahead {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let kept = self.kept.iter().position(|held| held == key);
        kept.map(|at| self.kept.remove(at)).expect("a kept key");
        match key {
            "shard#2" => Err(Fault::Transport),
            _ => Ok(Some(item())),
        }
    }

    fn ahead(&mut self, keys: &[String]) -> Vec<Option<Item>> {
        self.calls.push(keys.to_vec());
        self.kept.extend(keys.iter().cloned());
        let read = |key: &String| (key != "shard#2").then(item);
        keys.iter().map(read).collect()
    }

    fn forget(&mut self) {
        self.forgot += 1;
        self.kept.clear();
    }

    fn write(&mut self, _: &str, _: &Write) -> Result<Version, Fault> {
        Err(Fault::Unsent)
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([7; 16]).unwrap()
    }
}

/// A `Noted` that kept the trait's default for `ahead` or `forget` would send nothing ahead and drop nothing:
/// the exchange it holds would read each record by a request of its own.
#[test]
fn a_read_ahead_reaches_the_exchange_is_marked_once_and_counts_a_kept_fault_at_its_get() {
    let readings = Rc::new(Cell::new(0_u64));
    let clock = {
        let readings = Rc::clone(&readings);
        move || {
            readings.set(readings.get() + 1);
            Ok(readings.get())
        }
    };
    let (failures, marks) = (Failures::default(), Marks::new(clock));
    let mut noted = Noted::new(Ahead::default(), &failures, &marks);
    let keys = ["shard#1".to_owned(), "shard#2".to_owned()];
    assert_eq!(noted.ahead(&keys), [Some(item()), None]);
    assert_eq!(noted.exchange.calls, [keys.to_vec()]);
    assert_eq!(readings.get(), 1, "one mark behind the request");
    assert_eq!(
        failures.take(),
        [],
        "a fault is counted where a get takes it"
    );
    assert_eq!(noted.get("shard#1"), Ok(Some(item())));
    assert_eq!(noted.get("shard#2"), Err(Fault::Transport));
    let failed = Failed {
        source: STORE,
        first: "GetItem of shard#2 returned Transport".to_owned(),
        count: 1,
        fault: Some("Transport".to_owned()),
    };
    assert_eq!(failures.take(), [failed]);
    noted.ahead(&keys);
    noted.forget();
    assert_eq!((noted.exchange.forgot, noted.exchange.kept.len()), (1, 0));
}
