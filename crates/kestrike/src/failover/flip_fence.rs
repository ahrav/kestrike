//! FLIP-FENCE performs the device half of a takeover on the volume its shard has left.
//!
//! A flip changes the shard's active volume while the displaced owner retains the old volume's reservation; that
//! owner's poll ends its tenure once it reads the records. [`fence`] runs on a host whose pair the left volume's
//! record enrolls for a live attach; the standby that the shard record named before the flip is such a host. The
//! sequence reads the volume record and the shard record, requires that the shard record names another active
//! volume, takes Report #1, registers the own pair when that Report omits it, and issues the Preempt-and-Abort of
//! the holder's key that [`LineagePreempt::resolve`] admits. The preempted holder's next medium command ends with a
//! reservation conflict, which its serving authority reads as a deposition.
//!
//! - LEFT-VOLUME: each device command follows a read of both records on which the shard record names another active
//!   volume and the volume record reads active or retired for this shard. A volume holds one generation of one
//!   shard, so every holder on a left volume belongs to a tenure the flip superseded.
//! - RECORDS-UNCHANGED: the sequence reads records and issues device commands only. The own pair holds the left
//!   volume's reservation afterwards.
//! - ARMED-WAIT: a waiting host runs the sequence at its first role read that classifies its volume retired, on a
//!   thread whose test set [`ARMED`], and [`OUTCOMES`] keeps each result.

use std::cell::{Cell, RefCell};

use crate::failover::evidence::{NotSole, Pair, Registrant};
use crate::failover::flip::{VolumeMismatch, volume_state};
use crate::failover::identity::Key as ReservationKey;
use crate::failover::records::{ShardRecord, VolumeRecord, VolumeState};
use crate::failover::restart::{
    Driver, Failed, Local, LocalSource, Restart, bound, enrolled, parse,
};
use crate::failover::takeover::Device;
use crate::host::Inputs;
use crate::host::inputs::restart;
use crate::storage::store::{Client, Key, Store, StoreError, WatermarkLog};
use crate::storage::{HolderRefusal, LineagePreempt};

thread_local! {
    /// Arms [`waiting`] on this thread.
    pub(crate) static ARMED: Cell<bool> = const { Cell::new(false) };
    /// The result of each sequence [`waiting`] ran on this thread.
    pub(crate) static OUTCOMES: RefCell<Vec<Result<LeftFenced, Refused>>> =
        const { RefCell::new(Vec::new()) };
}

/// Runs [`fence`] for the waiting host of `inputs` on an armed thread and records its result.
pub(crate) fn waiting<S: Store, L: WatermarkLog, D: Device>(
    inputs: &Inputs,
    client: &mut Client<S, L>,
    local: &impl LocalSource,
    device: &mut D,
) {
    if ARMED.get() {
        let outcome = fence(&restart(inputs, &[]), client, local, device);
        OUTCOMES.with_borrow_mut(|outcomes| outcomes.push(outcome));
    }
}

/// The check that refused; each refusal precedes the preempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refused {
    /// A record read failed.
    Records(StoreError),
    /// The shard record names the volume active, or the volume record reads a state before active or names another
    /// shard.
    Held,
    Local(Local),
    Driver(Driver),
    Ready(Failed),
    HostId(Failed),
    Report(Failed),
    Unparsed(NotSole),
    Holder(HolderRefusal),
    Register(Failed),
    Preempt(Failed),
}

/// A completed fence: the key its preempt named, and whether the sequence registered the own pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LeftFenced {
    pub(crate) preempted: ReservationKey,
    pub(crate) registered: bool,
}

/// The volume record of `restart.holder.volume` under LEFT-VOLUME, read before the shard record.
fn left<S: Store, L: WatermarkLog>(
    restart: &Restart<'_>,
    client: &mut Client<S, L>,
) -> Result<VolumeRecord, Refused> {
    let volume = client
        .read::<VolumeRecord>(Key::Volume(restart.holder.volume))
        .map_err(Refused::Records)?;
    let shard = client
        .read::<ShardRecord>(Key::Shard(restart.shard))
        .map_err(Refused::Records)?;
    let gone = matches!(
        volume_state(shard.value(), volume.value()),
        Err(VolumeMismatch::ActiveElsewhere) | Ok(VolumeState::Retired)
    );
    let own = (volume.value().shard).is_none_or(|named| named == restart.shard);
    match gone && own {
        true => Ok(volume.into_value()),
        false => Err(Refused::Held),
    }
}

/// Runs FLIP-FENCE for the host and volume of `restart.holder` through `client`, the local record of `local` and
/// `device`.
///
/// # Errors
///
/// [`Refused`] at the first failed check, which ends the sequence.
pub(crate) fn fence<S: Store, L: WatermarkLog, D: Device>(
    restart: &Restart<'_>,
    client: &mut Client<S, L>,
    local: &impl LocalSource,
    device: &mut D,
) -> Result<LeftFenced, Refused> {
    let volume = left(restart, client)?;
    let own = bound(&restart.holder, local, &volume).map_err(Refused::Local)?;
    device.start().map_err(Refused::Driver)?;
    device.ready().map_err(Refused::Ready)?;
    device.set_host_id(own.exhid).map_err(Refused::HostId)?;
    let filler = Registrant {
        cntlid: 0,
        holder: false,
        pair: own,
    };
    let mut entries = vec![filler; restart.limits.registrants() as usize];
    let first = device.report().map_err(Refused::Report)?;
    let report = parse(restart.limits, &first, &mut entries).map_err(Refused::Unparsed)?;
    let volume = left(restart, client)?;
    enrolled(&restart.holder, &volume, own).map_err(Refused::Local)?;
    let admitted: Vec<Pair> = volume.admitted(report.entries).copied().collect();
    let preempt = LineagePreempt::resolve(
        &report,
        &admitted,
        volume.recorded_beside(restart.holder.host),
        own,
        &restart.bounds,
    )
    .map_err(Refused::Holder)?;
    let registered = !report.entries.iter().any(|entry| entry.pair == own);
    if registered {
        device.register(own).map_err(Refused::Register)?;
    }
    left(restart, client)?;
    device.preempt(preempt).map_err(Refused::Preempt)?;
    Ok(LeftFenced {
        preempted: preempt.preempted(),
        registered,
    })
}
