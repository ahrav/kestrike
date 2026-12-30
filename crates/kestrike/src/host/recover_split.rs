use std::sync::{Arc, Mutex, PoisonError};

use super::{
    Boundary, Cause, Check, Connect, Ended, Exit, Fencer, Inputs, RecoveryKind, RecoveryRefusal,
    RecoveryStatus, Rerun, Role, ServingClock, Sources, Tenure, concluded, contain, finish, inputs,
    reserved, restart, restart_exit, soured, survey, taken, time_namespace, unsequenced,
};
use crate::failover::attachments::ControlPlane;
use crate::failover::evidence::Pair;
use crate::failover::fresh;
use crate::failover::identity::Split;
use crate::failover::records::{Ancestry, Follow, ShardRecord, VolumeRecord};
use crate::failover::restart::{Failed, LocalSource, THROTTLE_HOLDS};
use crate::host::gate::HostGate;
use crate::net::ownership::Shard;
use crate::storage::store::{Client, Key, Leading, Refusal, Store, StoreError, WatermarkLog};
use crate::storage::{Disk, IO_UNIT, Platform, Unwritten};

const LAID_ROUNDS: usize = 4;

#[derive(Debug)]
pub enum Part {
    Leads(Boundary),
    Follows {
        shard: Shard,
        leader: Shard,
        leading: Arc<Leading>,
        own: Pair,
    },
}

#[derive(Debug)]
pub struct Parts {
    leads: Mutex<Option<Boundary>>,
    leader: Shard,
    leading: Arc<Leading>,
    own: Pair,
    followers: Box<[Shard]>,
}

impl Parts {
    pub fn part(&self, range: usize) -> Option<Part> {
        let Some(above) = range.checked_sub(1) else {
            let mut leads = self.leads.lock().unwrap_or_else(PoisonError::into_inner);
            return leads.take().map(Part::Leads);
        };
        Some(Part::Follows {
            shard: *self.followers.get(above)?,
            leader: self.leader,
            leading: Arc::clone(&self.leading),
            own: self.own,
        })
    }
}

#[derive(Debug)]
pub struct Lead<D> {
    pub disk: D,
    pub parts: Parts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsplit {
    Leader(Option<Follow>),
    Range(u8, Option<Follow>),
    Standby,
    Count,
    Record(u8, StoreError),
    Used(u8, Unwritten),
    Unread(u8, Failed),
}

impl Unsplit {
    fn exit(&self) -> Exit {
        match self {
            Self::Unread(..) => Exit::Rerun(Rerun::Unactivated),
            _ => Exit::Fault(self.to_string()),
        }
    }
}

impl std::fmt::Display for Unsplit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Leader(None) => f.write_str(
                "split volume: the leading shard's record names no split, so its volume belongs to one owner",
            ),
            Self::Leader(Some(held)) => write!(
                f,
                "split volume: the leading shard's record names range {} of {} under shard {}, and the start \
                 is of another split",
                held.range.index(),
                held.range.count(),
                held.leader.get()
            ),
            Self::Range(range, held) => write!(
                f,
                "split volume: the record of range {range} follows another leader or range: {held:?}"
            ),
            Self::Standby => f.write_str(
                "split volume: this build has no standby, takeover, handoff or flip of a split volume, and the \
                 leading shard's record names a standby or a spare",
            ),
            Self::Count => f.write_str("split volume: each range above 0 needs one shard of its own"),
            Self::Record(range, error) => {
                write!(f, "split volume: the record of range {range}: {error:?}")
            }
            Self::Used(range, held) => write!(
                f,
                "split volume: range {range} has no tenure in its record's generation, and its root slots \
                 hold it back: {held:?}. A range that lost its record needs a new volume"
            ),
            Self::Unread(range, failed) => {
                write!(f, "split volume: the root slots of range {range}: {failed:?}")
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Ranges<'r> {
    pub count: u8,
    /// The length of one range, in bytes.
    pub length: u64,
    pub followers: &'r [Shard],
}

impl Ranges<'_> {
    fn split(&self, range: usize) -> Option<Split> {
        Split::new(self.count, u8::try_from(range).ok()?)
    }

    fn admits(&self, role: Role, record: &ShardRecord) -> Result<(), Unsplit> {
        if usize::from(self.count) != self.followers.len() + 1 {
            return Err(Unsplit::Count);
        }
        let own = |held: &Follow| {
            held.leader == record.shard && Some(held.range) == self.split(0) && held.under == 0
        };
        if !record.follow.as_ref().is_some_and(own) {
            return Err(Unsplit::Leader(record.follow));
        }
        let waits = matches!(role, Role::Standby { .. } | Role::Unnamed);
        match waits || record.standby.is_some() || record.spare.is_some() {
            true => Err(Unsplit::Standby),
            false => Ok(()),
        }
    }
}

pub fn lead<'a, P, D, C, S, L, R, K>(
    (_gate, time): (&HostGate, &time_namespace::Source<'_>),
    ranges: Ranges<'_>,
    inputs: &Inputs,
    vet: impl FnOnce(&mut Client<S, L>, Role, &VolumeRecord, &ShardRecord) -> Result<(), String>,
    sources: Sources<'_, S, L, R, K>,
    mut fencer: Fencer<'a, P, D, C>,
    (recovery, now_us): (&mut RecoveryStatus, u64),
) -> Result<Lead<D>, Box<Ended<'a, D>>>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
    S: Store,
    L: WatermarkLog,
    R: fresh::LocalRecords + LocalSource,
    K: ControlPlane,
{
    if let Err(refused) = time_namespace::check(time) {
        let cause = Cause::TimeNamespace(refused);
        let exit = Exit::Rerun(Rerun::TimeNamespace);
        return Err(unsequenced(fencer, (), exit, Some(cause)));
    }
    let Sources {
        client,
        local,
        plane,
        refusals,
    } = sources;
    let ahead = contain(|| {
        let read = survey(client, inputs.shard(), inputs.holder());
        let (role, volume, record) = read.map_err(|_| Exit::Rerun(Rerun::Records))?;
        if role == Role::Retired {
            return Err(Exit::Retired);
        }
        let admitted = ranges.admits(role, &record).map_err(|why| why.to_string());
        let vetted = admitted.and_then(|()| vet(client, role, &volume, &record));
        vetted.map_err(Exit::Fault)?;
        Ok((role == Role::Fresh, record, volume.layout.units))
    });
    let (first, record, units) = match ahead.unwrap_or(Err(Exit::Rerun(Rerun::Unwound))) {
        Ok(read) => read,
        Err(exit) => return Err(unsequenced(fencer, (), exit, None)),
    };
    recovery.start(
        match first {
            true => RecoveryKind::Fresh,
            false => RecoveryKind::Restart,
        },
        now_us,
    );
    let mut bumped = false;
    let acquired = contain(|| {
        let sources = Sources {
            client: &mut *client,
            local,
            plane,
            refusals,
        };
        let dated = (&mut *recovery, now_us);
        let began = (first, inputs, &[][..]);
        let boundary = reserved(began, sources, &mut fencer, dated, &mut bumped)?;
        bumped = true;
        for (range, shard) in (1..).zip(ranges.followers) {
            let split = ranges.split(range).ok_or(Unsplit::Count);
            let base = range as u64 * (ranges.length / IO_UNIT as u64);
            let laid = split.and_then(|split| {
                laid(client, &record, (*shard, split), || {
                    let first = boundary.session().first_of_generation();
                    fencer.used(boundary.fenced(), (base, units), first)
                })
            });
            laid.map_err(|why| (why.exit(), None))?;
        }
        Ok(boundary)
    });
    let acquired = acquired.unwrap_or(Err((Exit::Rerun(Rerun::Unwound), None)));
    let of = |boundary: &Boundary| (boundary.session().target(), boundary.lineage());
    let (boundary, mut disk) = concluded(acquired, of, fencer, recovery)
        .map_err(|ended| Box::new(Ended { bumped, ..*ended }))?;
    disk.admit_medium(boundary.fenced());
    Ok(Lead {
        disk,
        parts: Parts {
            leader: boundary.session().shard(),
            leading: Arc::new(Leading::of(boundary.session())),
            own: boundary.fenced().own(),
            followers: ranges.followers.into(),
            leads: Mutex::new(Some(boundary)),
        },
    })
}

fn laid<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    leader: &ShardRecord,
    (shard, range): (Shard, Split),
    used: impl FnOnce() -> Result<Option<Unwritten>, Failed>,
) -> Result<(), Unsplit> {
    let failed = |error| Unsplit::Record(range.index(), error);
    let mut used = Some(used);
    let mut unused = || match used.take().map(|used| used()) {
        None | Some(Ok(None)) => Ok(()),
        Some(Ok(Some(held))) => Err(Unsplit::Used(range.index(), held)),
        Some(Err(error)) => Err(Unsplit::Unread(range.index(), error)),
    };
    let first = ShardRecord {
        shard,
        attempts: 0,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        follow: Some(Follow {
            leader: leader.shard,
            range,
            under: 0,
        }),
        ..*leader
    };
    let mut last = StoreError::Unknown;
    for _ in 0..LAID_ROUNDS {
        match client.read::<ShardRecord>(Key::Shard(shard)) {
            Ok(read) => {
                let held = read.value();
                let own = |held: &Follow| held.leader == leader.shard && held.range == range;
                if !held.follow.as_ref().is_some_and(own) {
                    return Err(Unsplit::Range(range.index(), held.follow));
                }
                return match held.attempts > 0 && held.generation == leader.generation {
                    true => Ok(()),
                    false => unused(),
                };
            }
            Err(StoreError::Absent) => unused()?,
            Err(error) => return Err(failed(error)),
        }
        match client.again(THROTTLE_HOLDS, |client| client.create_shard(first)) {
            Ok(_) => return Ok(()),
            Err(error @ (StoreError::Unknown | StoreError::Refused(Refusal::Condition))) => {
                last = error;
            }
            Err(error) => return Err(failed(error)),
        }
    }
    Err(failed(last))
}

pub fn opened<'a, P, D, C, S, L>(
    (_gate, time): (&HostGate, &time_namespace::Source<'_>),
    part: Part,
    inputs: &Inputs,
    client: &mut Client<S, L>,
    mut fencer: Fencer<'a, P, D, C>,
    clock: Box<dyn ServingClock>,
    (recovery, now_us): (&mut RecoveryStatus, u64),
) -> Result<Box<Tenure<'a, P, D>>, Box<Ended<'a, D>>>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
    S: Store,
    L: WatermarkLog,
{
    if let Err(refused) = time_namespace::check(time) {
        let cause = Cause::TimeNamespace(refused);
        let exit = Exit::Rerun(Rerun::TimeNamespace);
        return Err(unsequenced(fencer, clock, exit, Some(cause)));
    }
    recovery.start(RecoveryKind::Restart, now_us);
    let mut clock = Some(clock);
    let acquired = contain(|| {
        let boundary = match part {
            Part::Leads(boundary) => {
                let own = boundary.session().shard() == inputs.shard();
                own.then_some(()).ok_or_else(misplaced)?;
                let restart = inputs::restart(inputs, &[]);
                (boundary.reported(&restart, client, &mut fencer)).map_err(unopened)?
            }
            Part::Follows {
                shard,
                leader,
                leading,
                own,
            } => {
                (shard == inputs.shard())
                    .then_some(())
                    .ok_or_else(misplaced)?;
                let leads = inputs.of_shard(leader);
                let restart = inputs::restart(&leads, &[]);
                let followed = restart.follow(client, (shard, &leading), own, &mut fencer);
                let restarted = followed.map_err(unopened)?;
                Boundary::Restarted(Box::new(restarted))
            }
        };
        let clock = clock.take().expect("one part takes the serving clock once");
        Ok(taken(inputs, clock, boundary))
    });
    let acquired = acquired.unwrap_or(Err((Exit::Rerun(Rerun::Unwound), None)));
    let sour = soured(clock);
    finish(acquired, fencer, recovery).map_err(|ended| match sour {
        true => super::unwound(*ended),
        false => ended,
    })
}

fn misplaced() -> super::Unacquired {
    let words = "split volume: the thread's inputs name another shard than its part";
    (Exit::Fault(words.to_owned()), None)
}

fn unopened(check: Check) -> super::Unacquired {
    let refused = restart::Refused {
        check,
        flip: None,
        recovery: None,
    };
    let exit = match restart_exit(&refused) {
        Exit::Refused(_) => Exit::Rerun(Rerun::Unactivated),
        exit => exit,
    };
    let class = RecoveryRefusal::from(&refused);
    (exit, Some((class, Cause::Restart(refused.check))))
}
