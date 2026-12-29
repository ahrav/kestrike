//! During soak startup, enrolled volumes use record labels to coordinate formatting and replay.

use super::SoakFailure;
use super::store::VolumeLabel;
use crate::entropy::{nonce_from, os_entropy};
use crate::failover::records::{Label, LabelState};
use crate::failover::report::StoreClass;
use crate::host::renewal::{Own, Renewal};
use crate::storage::store::StoreError;
use crate::storage::{
    Basis, Disk, FormatId, MetadataOutcome, Platform, Readiness, StoreLabel, Volume,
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
/// label's ID. On [`Own::Superseded`], `format` returns `Ok(())` before writing the pending label or formatting
/// `volume`.
///
/// # Errors
///
/// [`SoakFailure::Label`] when the handle lacks an enrolled read on the record basis, its enrolled read names
/// another tenure, or the handle answers [`Own::Foreign`]; [`SoakFailure::Records`] when the handle's client read
/// or the pending label's write fails; [`SoakFailure::Metadata`] when the format refuses.
pub(crate) fn format<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: Option<&mut Renewal<'_>>,
) -> Result<(), SoakFailure> {
    let records = match labeled(volume, records, true)? {
        None => return volume.format_from(os_entropy).map_err(metadata),
        Some((Own::Matched, records)) => records,
        Some(_) => return Ok(()),
    };
    if !volume.format_admitted() {
        return Err(metadata(volume.metadata_outcome()));
    }
    if !window_open(volume) {
        return Ok(());
    }
    let Ok(id) = nonce_from(os_entropy) else {
        return Err(metadata(volume.format_undrawn()));
    };
    if !window_open(volume) {
        return Ok(());
    }
    #[cfg(test)]
    AT_LABEL_WRITE.with_borrow_mut(|hook| hook.take().map(|mut hook| hook()));
    records
        .write_label(volume.tenure(), FormatId(id), LabelState::Pending)
        .map_err(|error| self::records(&error))?;
    match records.enrolled() {
        Some(read) => volume.format_under(read).map_err(metadata),
        None => Err(SoakFailure::Label),
    }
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

/// `read_step` sends a read when one is due, or when the handle answers [`Own::Superseded`] on the record basis.
/// After a read, authority withdrawal takes precedence over the read result and yields [`SoakFailure::Withdrawn`].
/// While the tenure stands, `StoreError::Unavailable` from `records.read` yields [`SoakFailure::Records`] when the handle answers [`Own::Superseded`] on the record basis and [`Step::Closed`] otherwise.
///
/// # Errors
///
/// [`SoakFailure::Label`] when the handle lacks an enrolled read on the record basis, its enrolled read names another tenure, the handle answers [`Own::Foreign`], or the handle answers [`Own::Superseded`] on the record basis and the read succeeds without a withdrawal.
/// While the tenure stands, `read_step` returns [`SoakFailure::Records`] if the handle's client read fails, if `records.read` returns a store error other than `StoreError::Unavailable`, or if `records.read` returns `StoreError::Unavailable` while the handle answers [`Own::Superseded`] on the record basis.
/// [`SoakFailure::Withdrawn`] on a read that withdrew the tenure.
pub(crate) fn read_step<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: &mut Renewal<'_>,
) -> Result<Step, SoakFailure> {
    let superseded = enrolled_for(volume, records, false)? == Some(Own::Superseded)
        && volume.window_basis() == Some(Basis::Record);
    if !superseded && !records.due(volume, 0) {
        return Ok(Step::Idle);
    }
    let read = records.read(volume, 0);
    if let Some(cause) = volume.authority_withdrawal() {
        return Err(SoakFailure::Withdrawn { cause });
    }
    match read {
        Err(error) if superseded || error != StoreError::Unavailable => Err(self::records(&error)),
        Err(error) => Ok(Step::Closed {
            store: Some(StoreClass::from(&error)),
        }),
        Ok(()) if superseded => Err(SoakFailure::Label),
        Ok(()) if window_open(volume) => Ok(Step::Renewed),
        Ok(()) if volume.serving_window().2 > records.sent_at() => Ok(Step::Idle),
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
/// `begin_replay` returns `Ok(None)` when the handle answers [`Own::Superseded`].
///
/// # Errors
///
/// [`SoakFailure::Label`] when the handle lacks an enrolled read on the record basis, its enrolled read names
/// another tenure, the handle answers [`Own::Foreign`], or the pending label's format ID differs from the volume's;
/// [`SoakFailure::Records`] when the handle's client read or the commit's write fails.
pub(crate) fn begin_replay<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    records: Option<&mut Renewal<'_>>,
) -> Result<Option<bool>, SoakFailure> {
    if !window_open(volume) {
        return Ok(None);
    }
    let records = match labeled(volume, records, true)? {
        None => None,
        Some((Own::Matched, records)) => {
            match commit(volume, records)? {
                Some(true) => {}
                ended => return Ok(ended),
            }
            #[cfg(test)]
            AT_COMMIT.with_borrow_mut(|hook| hook.take().map(|mut hook| hook()));
            if !window_open(volume) {
                return Ok(None);
            }
            Some(records)
        }
        Some(_) => return Ok(None),
    };
    let feed = volume.storage().feed_contract();
    let begun = match records.as_deref().and_then(Renewal::enrolled) {
        Some(read) => volume.begin_replay_under(read, feed, 0),
        None => volume.begin_replay(feed, 0),
    };
    Ok(Some(begun.is_ok()))
}

#[cfg(test)]
thread_local! {
    /// A one-shot test step that runs behind a successful label commit, ahead of the replay's second window sample.
    pub(crate) static AT_COMMIT: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    /// The hook runs once after `window_open(volume)` returns true and before the next `write_label` call.
    pub(crate) static AT_LABEL_WRITE: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

/// When the handle's enrolled read names the volume's tenure, a successful answer is [`Own::Matched`] or
/// [`Own::Superseded`]. Off the record basis, a handle with no enrolled read answers `None`.
///
/// # Errors
///
/// [`SoakFailure::Label`] when the handle lacks an enrolled read on the record basis, its enrolled read names
/// another tenure, or the handle answers [`Own::Foreign`]; [`SoakFailure::Records`] when the handle's client read
/// fails.
fn enrolled_for<P: Platform, D: Disk>(
    volume: &Volume<'_, '_, P, D>,
    records: &mut Renewal<'_>,
    fresh: bool,
) -> Result<Option<Own>, SoakFailure> {
    match records.enrolled() {
        None => return unlabeled(volume).map(|()| None),
        Some(read) if read.names_tenure(volume.tenure()) => {}
        Some(_) => return Err(SoakFailure::Label),
    }
    let own = match fresh {
        true => records.enrolled_read(volume.tenure()),
        false => records.enrolled_own(volume.tenure()),
    };
    match own {
        Ok(Own::Foreign) => Err(SoakFailure::Label),
        Ok(own) => Ok(Some(own)),
        Err(error) => Err(self::records(&error)),
    }
}

/// The handle that takes the label's writes with its [`Own`] answer: one whose enrolled read names the volume's
/// tenure, or `None` off the record basis for a handle with no enrolled read.
fn labeled<'h, 'c, P: Platform, D: Disk>(
    volume: &Volume<'_, '_, P, D>,
    records: Option<&'h mut Renewal<'c>>,
    fresh: bool,
) -> Result<Option<(Own, &'h mut Renewal<'c>)>, SoakFailure> {
    match records {
        Some(records) => Ok(enrolled_for(volume, records, fresh)?.map(|own| (own, records))),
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
) -> Result<Option<bool>, SoakFailure> {
    if volume.readiness() != Readiness::Loaded {
        return Ok(Some(false));
    }
    let pending = records
        .enrolled()
        .and_then(|read| read.value().label)
        .filter(|label| label.state == LabelState::Pending);
    let Some(Label { id, .. }) = pending else {
        return Ok(Some(true));
    };
    if volume.format_id() != Some(id) {
        return Err(SoakFailure::Label);
    }
    if !window_open(volume) {
        return Ok(None);
    }
    #[cfg(test)]
    AT_LABEL_WRITE.with_borrow_mut(|hook| hook.take().map(|mut hook| hook()));
    records
        .write_label(volume.tenure(), id, LabelState::Committed)
        .map(|()| Some(true))
        .map_err(|error| self::records(&error))
}

pub(super) fn digits(format: FormatId) -> String {
    format.0.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn unwritten(error: &std::io::Error) -> SoakFailure {
    super::bound::complain(format_args!(
        "kestrike-soak: soak store: the label record: {error}"
    ));
    SoakFailure::Label
}

pub(super) fn unmarked(error: &std::io::Error) {
    super::bound::complain(format_args!(
        "kestrike-soak: soak store: the label record could not be marked behind this refusal: {error}. A store that stays unmarked can take the volume at a further run: start no run under this state directory while its soak-store/label reads otherwise than `none`, and escalate with this line and the failure's lines"
    ));
}

pub(super) fn format_kept<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    label: &mut VolumeLabel,
) -> Result<(), SoakFailure> {
    if !volume.format_admitted() {
        return Err(metadata(volume.metadata_outcome()));
    }
    let id = match label.kept() {
        StoreLabel::Pending(id) => id,
        _ => match nonce_from(os_entropy) {
            Ok(id) => FormatId(id),
            Err(_) => return Err(metadata(volume.format_undrawn())),
        },
    };
    label
        .write(StoreLabel::Pending(id))
        .map_err(|error| unwritten(&error))?;
    let formatted = volume.format_from(|bytes| {
        *bytes = id.0;
        Ok(())
    });
    formatted.map_err(metadata)
}

pub(super) fn commit_kept<P: Platform, D: Disk>(
    volume: &Volume<'_, '_, P, D>,
    label: &mut VolumeLabel,
) -> Result<(), SoakFailure> {
    match label.kept() {
        StoreLabel::Pending(id) if volume.format_id() == Some(id) => label
            .write(StoreLabel::Committed(id))
            .map_err(|error| unwritten(&error)),
        StoreLabel::Pending(_) => Err(SoakFailure::Label),
        _ => Ok(()),
    }
}
