//! Each [`Spell`] measures how long one side of a listed pair reads short.
//!
//! - HEARD-TIME: a spell counts the time between consecutive ticks that hear the side's host. A tick with a stale
//!   report of that host pauses the count and keeps the spell. A tick whose store reads are incomplete
//!   ([`super::Inputs::store`]) and whose view holds no record of the spell's shard does the same.
//! - ONE-HOST: a spell belongs to one host and one generation of the shard's record. A tick that reads the side
//!   whole ends it.
//! - CARRIED: a gate that takes another's record goes on with its spells. Each keeps the time it ran and pauses
//!   until the successor hears its host, and its start moves onto the successor's clock.

use std::collections::BTreeMap;

use super::{Observation, Reason, owner_serving, standby_waiting};
use crate::failover::records::{Host, ShardRecord};
use crate::net::ownership::{Shard, ShardGeneration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spell {
    host: Host,
    generation: ShardGeneration,
    began_us: u64,
    ran_us: u64,
    carried_us: u64,
    heard_us: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Spells {
    owners: BTreeMap<Shard, Spell>,
    standbys: BTreeMap<Shard, Spell>,
}

impl Spells {
    pub(super) fn hear(&mut self, observation: &Observation<'_>) {
        self.owners = heard(&self.owners, observation, |record, _| {
            (record.owner, owner_serving(record, observation).err())
        });
        self.standbys = heard(&self.standbys, observation, |record, standby| {
            (standby, standby_waiting(record, observation).err())
        });
    }

    /// Carries every spell across to a successor's clock (CARRIED). A start that `moved` cannot place ends its spell.
    pub(super) fn carry(&mut self, moved: &impl Fn(u64) -> Option<u64>) {
        self.unheard();
        for spells in [&mut self.owners, &mut self.standbys] {
            spells.retain(|_, spell| {
                spell.carried_us = spell.ran_us;
                let began_us = moved(spell.began_us);
                spell.began_us = began_us.unwrap_or(spell.began_us);
                began_us.is_some()
            });
        }
    }

    /// Pauses every spell.
    pub(super) fn unheard(&mut self) {
        let spells = self.owners.values_mut().chain(self.standbys.values_mut());
        spells.for_each(|spell| spell.heard_us = None);
    }

    /// Whether the owner of `record` has read out of service for longer than `bound_us`.
    pub(super) fn owner_outlasts(&self, record: &ShardRecord, bound_us: u64) -> bool {
        self.owner_ran_us(record) > Some(bound_us)
    }

    pub(super) fn owner_ran_us(&self, record: &ShardRecord) -> Option<u64> {
        spell(&self.owners, record, record.owner).map(|spell| spell.ran_us)
    }

    /// The part of [`Self::owner_ran_us`] that this gate heard itself.
    pub(super) fn owner_heard_us(&self, record: &ShardRecord) -> Option<u64> {
        let held = spell(&self.owners, record, record.owner);
        held.map(|spell| spell.ran_us.saturating_sub(spell.carried_us))
    }

    pub(super) fn owner_began_us(&self, record: &ShardRecord) -> Option<u64> {
        spell(&self.owners, record, record.owner).map(|spell| spell.began_us)
    }

    /// Whether the standby of `record` has read short of its wait entry for longer than `bound_us`.
    pub(super) fn standby_outlasts(&self, record: &ShardRecord, bound_us: u64) -> bool {
        let held = (record.standby).and_then(|standby| spell(&self.standbys, record, standby));
        held.is_some_and(|spell| spell.ran_us > bound_us)
    }
}

fn spell<'a>(
    spells: &'a BTreeMap<Shard, Spell>,
    record: &ShardRecord,
    host: Host,
) -> Option<&'a Spell> {
    (spells.get(&record.shard))
        .filter(|spell| (spell.host, spell.generation) == (host, record.generation))
}

fn heard(
    before: &BTreeMap<Shard, Spell>,
    observation: &Observation<'_>,
    side: impl Fn(&ShardRecord, Host) -> (Host, Option<Reason>),
) -> BTreeMap<Shard, Spell> {
    let now_us = observation.now_us;
    let next = |record: &ShardRecord| {
        let standby = record.standby.filter(|standby| *standby != record.owner)?;
        let (host, short) = side(record, standby);
        let held = spell(before, record, host);
        let spell = match (short?, held) {
            (Reason::Stale, held) => Spell {
                heard_us: None,
                ..*held?
            },
            (_, Some(held)) => {
                let since_us = held.heard_us.unwrap_or(now_us);
                Spell {
                    ran_us: (held.ran_us).saturating_add(now_us.saturating_sub(since_us)),
                    heard_us: Some(now_us),
                    ..*held
                }
            }
            (_, None) => Spell {
                host,
                generation: record.generation,
                began_us: now_us,
                ran_us: 0,
                carried_us: 0,
                heard_us: Some(now_us),
            },
        };
        Some((record.shard, spell))
    };
    let unread = |shard: &Shard| {
        !observation.inputs.store
            && (observation.shard(*shard)).is_none_or(|fact| fact.record.is_none())
    };
    let paused = (before.iter())
        .filter(|(shard, _)| unread(shard))
        .map(|(shard, held)| {
            let spell = Spell {
                heard_us: None,
                ..*held
            };
            (*shard, spell)
        });
    (observation.records().filter_map(next))
        .chain(paused)
        .collect()
}
