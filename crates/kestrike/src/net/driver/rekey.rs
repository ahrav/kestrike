//! The driver's rekey: every endpoint's client moves to a new key in one call, or none does.
//!
//! Invariants owned by this module:
//!
//! - ZERO LIVE: the commit is reached only where the driver's table holds no operation and every client's own check passed, which refuses while that client's request table holds an active or a draining request. An operation is live from its submit until it has left the table: one that waits for an engine's room, one an engine holds, a sent invalidate that awaits its INVALIDATED, and one whose terminal stands untaken or whose engine request still retires. A caller that holds an entry of its own for a request it has not submitted holds no operation here.
//! - ASKED FIRST, ALL OR NONE: the driver draws one boot nonce for each client, asks every client [`Client::can_rekey`](crate::net::client::Client::can_rekey), which changes nothing, and only where each passed calls [`Client::rekey`](crate::net::client::Client::rekey) on every client, in endpoint order, with no other call on any client between the first check and the last commit ([`asked_first`]). So a refusal changes no key, no session and no nonce at any client.
//! - A COMMIT THAT FAILS IS A DEFECT: a client's `rekey` refuses nothing its `can_rekey` passed while no other call on that client stands between the two, so an error inside the commit is reported apart, as [`RekeyFailed::Torn`]: the clients below its endpoint hold the new key and the others the old one. Its caller contains its runtime and makes no further call of the driver.
//! - EVERY ENDPOINT OPENS ANEW: a commit ends every client's session and every opening in flight, and each endpoint's policy record then reads as at the driver's first turn, at the generation it held. The next turn's passed time opens a session at each endpoint under the new key, by the policy's own decision, and the session serves once the owner holds that key; until then each opening fails and backs off as any opening does. For a slot of more than one endpoint the commit is a leaving of its serving endpoint: the router reads, ahead of the checks, which slots' serving endpoints the commit ends, by the qualification of any other leaving, and behind the commit each of them stands in the router's STANDBY RECOVERY, so an endpoint whose READY does not hold the slot's route is opened again with no request. A refusal leaves every record, every latch and every slot's recovery as it was.

use crate::entropy::nonce_from;
use crate::net::auth::{EntropyError, KeyEntry};
use crate::net::datagram::Datagrams;
#[cfg(test)]
use crate::net::driver_tests::{Plant, planted};
use crate::net::session::RekeyError;

use super::Driver;

/// Why [`Driver::rekey`] did not run; no key, no session and no nonce changed at any client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RekeyRefused {
    /// The driver's table holds `live` operations.
    Busy { live: u32 },
    /// A draw of a client's boot nonce failed, gave zero, or gave the nonce of an earlier client of this call, which reads [`EntropyError::Repeated`].
    Draw(EntropyError),
    /// The client of `endpoint`, the first in endpoint order that refuses, answered `error` to [`Client::can_rekey`](crate::net::client::Client::can_rekey).
    Client { endpoint: u32, error: RekeyError },
}

/// How [`Driver::rekey`] failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RekeyFailed {
    /// Nothing changed.
    Refused(RekeyRefused),
    /// A COMMIT THAT FAILS IS A DEFECT: the client of `endpoint` answered `error` to [`Client::rekey`](crate::net::client::Client::rekey) behind a check that passed at every client.
    Torn { endpoint: u32, error: RekeyError },
}

/// ASKED FIRST, ALL OR NONE over `clients`: asks each one `ask`, in endpoint order, and only where each passed calls `commit` on each one, in that order, with no other call on a client between. Each closure is handed the client's endpoint with the client. Generic over the client, so the model checker runs this procedure over tables of its own.
///
/// # Errors
///
/// `Refused` with the first refusal of `ask`, ahead of any commit, and `Torn` with the first error of `commit`.
fn asked_first<C>(
    clients: &mut [C],
    ask: impl Fn(usize, &C) -> Result<(), RekeyError>,
    mut commit: impl FnMut(usize, &mut C) -> Result<(), RekeyError>,
) -> Result<(), RekeyFailed> {
    let refused = |at: usize, error| {
        let endpoint = at as u32;
        RekeyFailed::Refused(RekeyRefused::Client { endpoint, error })
    };
    let torn = |at: usize, error| {
        let endpoint = at as u32;
        RekeyFailed::Torn { endpoint, error }
    };
    // A negative control's planted defect: each client is asked and committed ahead of the next one's check.
    #[cfg(test)]
    if planted(Plant::ClientByClient) {
        for (at, client) in clients.iter_mut().enumerate() {
            ask(at, client).map_err(|error| refused(at, error))?;
            commit(at, client).map_err(|error| torn(at, error))?;
        }
        return Ok(());
    }
    for (at, client) in clients.iter().enumerate() {
        ask(at, client).map_err(|error| refused(at, error))?;
    }
    for (at, client) in clients.iter_mut().enumerate() {
        commit(at, client).map_err(|error| torn(at, error))?;
    }
    Ok(())
}

impl<'m, D: Datagrams<'m>> Driver<'m, D> {
    /// Moves every endpoint's client to `keys` at `key_epoch`, or none: ZERO LIVE, then one boot nonce for each client from `nonce`, called once a client in endpoint order, then ASKED FIRST, ALL OR NONE. `keys` are the entries the driver was built with, under their new bytes; the driver keeps no byte of them behind the call. Behind a commit EVERY ENDPOINT OPENS ANEW, and the operations submitted from then on run under the new key epoch. The call reads no clock and runs no transport, and it allocates nothing, refused or committed: each drawn nonce stands in its client's place of the storage the build made and charged for them.
    ///
    /// # Errors
    ///
    /// `Refused`, with nothing changed: `Busy` while the table holds an operation, then `Draw` for the first draw that failed, gave zero or repeated an earlier client's, then `Client` with the first client's refusal in endpoint order, a replacement at its ring's own key epoch among them. `Torn` for an error inside the commit.
    pub fn rekey(
        &mut self,
        keys: &[KeyEntry<'_>],
        key_epoch: u32,
        mut nonce: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<(), RekeyFailed> {
        let refused = |cause| RekeyFailed::Refused(cause);
        let live = self.operations.live();
        if live > 0 {
            return Err(refused(RekeyRefused::Busy { live }));
        }
        for at in 0..self.clients.len() {
            let next =
                nonce_from(&mut nonce).map_err(|error| refused(RekeyRefused::Draw(error)))?;
            if self.nonces[..at].contains(&next) {
                return Err(refused(RekeyRefused::Draw(EntropyError::Repeated)));
            }
            self.nonces[at] = next;
        }
        let drawn = &self.nonces;
        // A commit ends every session, so what it leaves is read here, ahead of the checks and with no client changed.
        self.router.leaving(&self.clients);
        asked_first(
            &mut self.clients,
            |_, client| client.can_rekey(keys, key_epoch),
            |at, client| client.rekey(keys, key_epoch, drawn[at]),
        )?;
        self.router.rekeyed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{RekeyFailed, asked_first};
    use crate::net::auth::KeyError;
    use crate::net::session::RekeyError;

    /// A COMMIT THAT FAILS IS A DEFECT, told apart from a refusal: over three clients whose checks all pass, the second commit refuses. The answer is `Torn` with that endpoint and that error, the first client is committed and the third is not.
    #[test]
    fn a_commit_s_error_behind_three_passed_checks_reads_torn_and_ends_the_commits() {
        let error = RekeyError::Keys(KeyError::SameEpoch { epoch: 7 });
        let (mut committed, asked) = ([false; 3], Cell::new(0));
        let answered = asked_first(
            &mut committed,
            |_, _| {
                asked.set(asked.get() + 1);
                Ok(())
            },
            |at, committed| match at {
                1 => Err(error),
                _ => {
                    *committed = true;
                    Ok(())
                }
            },
        );
        let torn = RekeyFailed::Torn { endpoint: 1, error };
        assert_eq!(answered, Err(torn));
        assert_eq!((asked.get(), committed), (3, [true, false, false]));
    }
}

#[cfg(kani)]
mod verification {
    use super::{RekeyError, RekeyFailed, RekeyRefused, asked_first};
    use crate::net::requests::RequestCensus;
    use crate::net::session::quiescent;

    /// The tables of one proof: four clients' request tables.
    const TABLES: usize = 4;

    /// One client of the model: its request table's census, and whether its commit ran.
    #[derive(Clone, Copy)]
    struct Table {
        census: RequestCensus,
        committed: bool,
    }

    /// A table whose census holds any count of active and of draining requests whose sum a `u32` holds.
    fn table() -> Table {
        let (active, draining): (u32, u32) = (kani::any(), kani::any());
        kani::assume(active.checked_add(draining).is_some());
        Table {
            census: RequestCensus {
                active,
                draining,
                retired: kani::any(),
            },
            committed: false,
        }
    }

    /// The engine's rule for a client's check, over the model's census.
    fn ask(_at: usize, table: &Table) -> Result<(), RekeyError> {
        quiescent(table.census)
    }

    /// The commit of table `at`, which the model records.
    fn commit(_at: usize, table: &mut Table) -> Result<(), RekeyError> {
        table.committed = true;
        Ok(())
    }

    /// Whether `table` holds a live request, by its census's two counts themselves and not by the count the rule calls.
    fn live(table: &Table) -> bool {
        table.census.active > 0 || table.census.draining > 0
    }

    /// ZERO LIVE and ALL OR NONE over four tables of any census: a commit ran only where no table holds a live request, the tables then all committed, and a refusal names the first table that holds one and committed none. The harness reads a table as live from the census's two counts themselves, apart from the count the rule calls.
    #[kani::proof]
    #[kani::unwind(5)]
    fn the_commit_is_reached_only_with_no_live_request_in_any_of_four_tables() {
        let mut tables: [Table; TABLES] = std::array::from_fn(|_| table());
        let first_live = tables.iter().position(live);
        let answered = asked_first(&mut tables, ask, commit);
        let committed = tables.iter().filter(|table| table.committed).count();
        match (answered, first_live) {
            (Ok(()), None) => assert!(committed == TABLES),
            (Err(RekeyFailed::Refused(refused)), Some(at)) => {
                let census = tables[at].census;
                let named = RekeyRefused::Client {
                    endpoint: at as u32,
                    error: RekeyError::Busy { census },
                };
                assert!(refused == named && committed == 0);
            }
            _ => panic!("the answer and the tables' censuses disagree"),
        }
        kani::cover!(committed == TABLES);
        kani::cover!(first_live == Some(TABLES - 1));
    }

    /// The control: a check that leaves the first table's census out reaches the commit over a live request of that table. Whether it commits differs from the rule exactly where that table alone holds one; where another table holds one as well, both refuse, the control at that other table.
    #[kani::proof]
    #[kani::unwind(5)]
    fn a_planted_check_that_leaves_one_table_s_census_out_commits_over_a_live_request() {
        let mut tables: [Table; TABLES] = std::array::from_fn(|_| table());
        let quiet = |table: &Table| !live(table);
        let (rule, others) = (tables.iter().all(quiet), tables[1..].iter().all(quiet));
        let blind = |at: usize, table: &Table| match at {
            0 => Ok(()),
            _ => ask(at, table),
        };
        let answered = asked_first(&mut tables, blind, commit);
        let committed = tables.iter().all(|table| table.committed);
        kani::cover!(committed && live(&tables[0]));
        assert!(committed == answered.is_ok() && committed == others);
        assert!((committed != rule) == (others && live(&tables[0])));
    }
}
