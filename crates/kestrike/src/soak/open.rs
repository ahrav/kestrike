//! During soak startup, enrolled volumes use record labels to coordinate formatting and replay.

use super::SoakFailure;
use crate::entropy::{nonce_from, os_entropy};
use crate::failover::records::{Label, LabelState};
use crate::failover::report::StoreClass;
use crate::host::renewal::Renewal;
use crate::storage::store::StoreError;
use crate::storage::{Basis, Disk, FormatId, MetadataOutcome, Platform, Volume};

fn records(error: &StoreError) -> SoakFailure {
    SoakFailure::Records {
        class: StoreClass::from(error),
    }
}

fn metadata(outcome: MetadataOutcome) -> SoakFailure {
    SoakFailure::Metadata { outcome }
}

/// For an enrolled volume, `records` must successfully write the pending label before `volume` formats with the
/// label's ID.
pub(crate) fn format<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: Option<&mut Renewal<'_>>,
) -> Result<(), SoakFailure> {
    let Some(records) = records.filter(|records| records.enrolled().is_some()) else {
        unlabeled(volume)?;
        return volume.format_from(os_entropy).map_err(metadata);
    };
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

/// After a due read, authority withdrawal takes precedence over the read result and yields
/// [`SoakFailure::Withdrawn`].
pub(crate) fn read_step<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: &mut Renewal<'_>,
) -> Result<(), SoakFailure> {
    if records.enrolled().is_none() {
        unlabeled(volume)?;
    }
    if !records.due(volume, 0) {
        return Ok(());
    }
    let read = records.read(volume, 0);
    if let Some(cause) = volume.authority_withdrawal() {
        return Err(SoakFailure::Withdrawn { cause });
    }
    match read {
        Err(error) if error != StoreError::Unavailable => Err(self::records(&error)),
        _ => Ok(()),
    }
}

/// A record-basis volume admits a replay transition only while its record window reads open at this sample.
pub(crate) fn window_open<P: Platform, D: Disk>(volume: &mut Volume<'_, '_, P, D>) -> bool {
    volume.window_basis() != Some(Basis::Record) || volume.record_window_open()
}

pub(crate) fn begin_replay<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: Option<&mut Renewal<'_>>,
) -> Result<bool, SoakFailure> {
    if !window_open(volume) {
        return Ok(false);
    }
    match records.filter(|records| records.enrolled().is_some()) {
        Some(records) => commit(volume, records)?,
        None => unlabeled(volume)?,
    }
    let feed = volume.storage().feed_contract();
    Ok(volume.begin_replay(feed, 0).is_ok())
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
) -> Result<(), SoakFailure> {
    let pending = records
        .enrolled()
        .and_then(|read| read.value().label)
        .filter(|label| label.state == LabelState::Pending);
    let Some(Label { id, .. }) = pending else {
        return Ok(());
    };
    if volume.format_id() != Some(id) {
        return Err(SoakFailure::Label);
    }
    let target = volume.tenure().target();
    records
        .write_label(target, id, LabelState::Committed)
        .map_err(|error| self::records(&error))
}
