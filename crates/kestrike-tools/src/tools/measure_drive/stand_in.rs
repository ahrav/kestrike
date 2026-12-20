//! The stand-in client of the dry run and of the driver's cases: an in-memory store that admits
//! every request, decides it at the next turn in the order of admission, steps its own clock by
//! [`TURN_US`] a turn, names the owner 0, names itself as the one member [`MEMBER`] of the run and
//! reads the wall clock as 0. It keeps every published object in memory.

use std::collections::{BTreeMap, HashMap};

use super::client::{Admission, Client, Decided, Decision};

pub const TURN_US: u64 = 1_000;

/// The member the stand-in names in the samples header, with the value 1. A file of a dry run
/// holds it, so each line and the record that the pair's judge writes from the file name the
/// stand-in, whatever build the driver ran in.
pub const MEMBER: &str = "stand_in";

/// An object's metadata and its body.
type Object = (Vec<u8>, Vec<u8>);

#[derive(Default)]
pub struct StandIn {
    store: HashMap<u64, Object>,
    /// The requests admitted since the last turn: the token, the key and, for a PUT, its object.
    admitted: Vec<(u64, u64, Option<Object>)>,
    now_us: u64,
}

impl Client for StandIn {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.admitted.push((token, key, None));
        Admission::Admitted
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        let object = (metadata.to_vec(), body.to_vec());
        self.admitted.push((token, key, Some(object)));
        Admission::Admitted
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.now_us += TURN_US;
        for (token, key, object) in self.admitted.drain(..) {
            let decision = match (object, self.store.get(&key)) {
                (Some(object), _) => {
                    self.store.insert(key, object);
                    Decision::Published
                }
                (None, Some((metadata, body))) => Decision::Hit {
                    metadata: metadata.clone(),
                    body: body.clone(),
                },
                (None, None) => Decision::Miss,
            };
            decided.push(Decided {
                token,
                decision,
                owner: Some(0),
            });
        }
    }

    fn members(&self) -> BTreeMap<String, u64> {
        BTreeMap::from([(MEMBER.to_owned(), 1)])
    }

    fn now_us(&self) -> u64 {
        self.now_us
    }

    fn unix_us(&self) -> u64 {
        0
    }
}
