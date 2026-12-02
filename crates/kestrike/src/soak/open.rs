//! During soak startup, enrolled volumes use record labels to coordinate formatting and replay.

use super::SoakFailure;
use crate::entropy::{nonce_from, os_entropy};
use crate::failover::records::{Label, LabelState, ShardRecord};
use crate::failover::report::StoreClass;
use crate::failover::retire::Target;
use crate::host::renewal::Renewal;
use crate::storage::store::StoreError;
use crate::storage::{
    Basis, Disk, FormatId, MetadataOutcome, Platform, Readiness, Session, Volume,
};

fn records(error: &StoreError) -> SoakFailure {
    SoakFailure::Records {
        class: StoreClass::from(error),
        error: *error,
    }
}

fn metadata(outcome: MetadataOutcome) -> SoakFailure {
    SoakFailure::Metadata { outcome }
}

/// For an enrolled volume, `records` must successfully write the pending label before `volume` formats with the
/// label's ID.
///
/// # Errors
///
/// [`SoakFailure::Label`] on a record-basis tenure whose handle holds no enrolled read, or on any tenure whose
/// handle holds an enrolled read of another tenure; [`SoakFailure::Records`] when the pending label's write fails;
/// [`SoakFailure::Metadata`] when the format refuses.
pub(crate) fn format<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: Option<&mut Renewal<'_>>,
) -> Result<(), SoakFailure> {
    let Some(records) = labeled(volume, records)? else {
        return volume.format_from(os_entropy).map_err(metadata);
    };
    if !window_open(volume) {
        return Ok(());
    }
    let id = match nonce_from(os_entropy) {
        Ok(id) => FormatId(id),
        Err(error) => return volume.format_from(|_| Err(error)).map_err(metadata),
    };
    let target = volume.tenure().target();
    records
        .write_label(target, id, LabelState::Pending)
        .map_err(|error| self::records(&error))?;
    let formatted = volume.format_from(|bytes| {
        *bytes = id.0;
        Ok(())
    });
    formatted.map_err(metadata)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// No read was due.
    Idle,
    /// `Renewal::read` succeeded and the record window was open at the next sample.
    Renewed,
    /// The tenure stands. Either the read returned `StoreError::Unavailable`, whose class `store` holds, or the read
    /// succeeded and the next sample found the record window closed, with `store` `None`.
    Closed { store: Option<StoreClass> },
}

/// After a due read, authority withdrawal takes precedence over the read result and yields
/// [`SoakFailure::Withdrawn`]. While the tenure stands, `StoreError::Unavailable` maps to [`Step::Closed`].
///
/// # Errors
///
/// [`SoakFailure::Label`] ahead of any read where the handle's enrolled read is missing on the record basis or names
/// another tenure; [`SoakFailure::Withdrawn`] on a read that withdrew the tenure; [`SoakFailure::Records`] on a
/// store error other than `StoreError::Unavailable`.
pub(crate) fn read_step<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: &mut Renewal<'_>,
) -> Result<Step, SoakFailure> {
    enrolled_for(volume, records)?;
    if !records.due(volume, 0) {
        return Ok(Step::Idle);
    }
    let read = records.read(volume, 0);
    if let Some(cause) = volume.authority_withdrawal() {
        return Err(SoakFailure::Withdrawn { cause });
    }
    match read {
        Err(error) if error != StoreError::Unavailable => Err(self::records(&error)),
        Err(error) => Ok(Step::Closed {
            store: Some(StoreClass::from(&error)),
        }),
        Ok(()) if window_open(volume) => Ok(Step::Renewed),
        Ok(()) => Ok(Step::Closed { store: None }),
    }
}

/// A record-basis volume admits a replay transition only while its record window reads open at this sample.
pub(crate) fn window_open<P: Platform, D: Disk>(volume: &mut Volume<'_, '_, P, D>) -> bool {
    volume.window_basis() != Some(Basis::Record) || volume.record_window_open()
}

/// `Ok(None)` means a check found the record window closed before or after the label commit; the label stays
/// committed where the later check reads closed. `Ok(Some(true))` means the volume entered replay, and
/// `Ok(Some(false))` means the volume refused the transition after the last window check passed.
///
/// # Errors
///
/// [`SoakFailure::Label`] where the handle's enrolled read is missing on the record basis or names another tenure,
/// or where the pending label's format ID differs from the volume's; [`SoakFailure::Records`] when the commit's
/// write fails.
pub(crate) fn begin_replay<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: Option<&mut Renewal<'_>>,
) -> Result<Option<bool>, SoakFailure> {
    if volume.readiness() != Readiness::Loaded {
        return Ok(Some(false));
    }
    if !window_open(volume) {
        return Ok(None);
    }
    if let Some(records) = labeled(volume, records)? {
        if !commit(volume, records)? {
            return Ok(Some(false));
        }
        #[cfg(test)]
        AT_COMMIT.with_borrow_mut(|hook| hook.take().map(|mut hook| hook()));
        if !window_open(volume) {
            return Ok(None);
        }
    }
    let feed = volume.storage().feed_contract();
    Ok(Some(volume.begin_replay(feed, 0).is_ok()))
}

#[cfg(test)]
thread_local! {
    /// A one-shot test step that runs behind a successful label commit, ahead of the replay's second window sample.
    pub(crate) static AT_COMMIT: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

/// Whether `record` names `session`: its shard, `(g, owner, E)` and active volume.
fn names(record: &ShardRecord, session: &Session) -> bool {
    record.shard == session.shard()
        && Target::of(record) == session.target()
        && record.active == session.active()
}

/// Whether the handle holds an enrolled read that names the volume's tenure and equals the shard record of the
/// handle's own client. Off the record basis, a handle with no enrolled read answers `false`.
///
/// # Errors
///
/// [`SoakFailure::Label`] for a handle with no enrolled read on the record basis, for an enrolled read that names
/// another tenure on any basis, and for one that differs from the record the handle's client reads;
/// [`SoakFailure::Records`] when that client read fails.
fn enrolled_for<P: Platform, D: Disk>(
    volume: &Volume<'_, '_, P, D>,
    records: &mut Renewal<'_>,
) -> Result<bool, SoakFailure> {
    match records.enrolled() {
        None => return unlabeled(volume).map(|()| false),
        Some(read) if names(read.value(), volume.tenure()) => {}
        Some(_) => return Err(SoakFailure::Label),
    }
    match records.enrolled_own(|record| names(record, volume.tenure())) {
        Ok(true) => Ok(true),
        Ok(false) => Err(SoakFailure::Label),
        Err(error) => Err(self::records(&error)),
    }
}

/// The handle that takes the label's writes: one whose enrolled read names the volume's tenure, or `None` off the
/// record basis for a handle with no enrolled read.
fn labeled<'h, 'c, P: Platform, D: Disk>(
    volume: &Volume<'_, '_, P, D>,
    records: Option<&'h mut Renewal<'c>>,
) -> Result<Option<&'h mut Renewal<'c>>, SoakFailure> {
    match records {
        Some(records) => Ok(enrolled_for(volume, records)?.then_some(records)),
        None => unlabeled(volume).map(|()| None),
    }
}

fn unlabeled<P: Platform, D: Disk>(volume: &Volume<'_, '_, P, D>) -> Result<(), SoakFailure> {
    match volume.window_basis() {
        Some(Basis::Record) => Err(SoakFailure::Label),
        _ => Ok(()),
    }
}

fn commit<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: &mut Renewal<'_>,
) -> Result<bool, SoakFailure> {
    if volume.readiness() != Readiness::Loaded {
        return Ok(false);
    }
    let pending = records
        .enrolled()
        .and_then(|read| read.value().label)
        .filter(|label| label.state == LabelState::Pending);
    let Some(Label { id, .. }) = pending else {
        return Ok(true);
    };
    if volume.format_id() != Some(id) {
        return Err(SoakFailure::Label);
    }
    let target = volume.tenure().target();
    records
        .write_label(target, id, LabelState::Committed)
        .map(|()| true)
        .map_err(|error| self::records(&error))
}
