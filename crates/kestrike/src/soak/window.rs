//! The close's sample of the record window: what one sample reads, and how it tells a withdrawal of the run's
//! authority from a window that closed with none. A call takes one sample, and none where a withdrawal stands ahead
//! of it.

use std::io::Write;

use super::Soak;
use crate::storage::{Disk, Platform};

/// What [`Soak::sample`] read of the record window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sample {
    /// The run is off the record basis, or the window read open and no withdrawal stands behind the sample.
    Open,
    /// The window read closed and no withdrawal stands behind the sample.
    Closed,
    /// A withdrawal stands: one that stood ahead of the call, which then takes no sample, or one that the sample
    /// was the first to see.
    Withdrawn,
}

impl<P: Platform, D: Disk, W: Write> Soak<'_, '_, P, D, W> {
    /// One sample of the record window, which the close takes at its entry, at a blocked pass of its read-back and
    /// at the pass that ends the read-back. Each of the three records `Unrenewed` for [`Sample::Closed`] alone.
    ///
    /// A withdrawal that stands ahead ends the call with no reading of the serving clock. The withdrawal is asked
    /// again behind the sample, since the sample can be the first to see one: a suspend is seen at a reading of
    /// the serving clock, which closes the window and withdraws the authority.
    pub(super) fn sample(&mut self) -> Sample {
        if self.volume.window_basis() != Some(crate::storage::Basis::Record) {
            return Sample::Open;
        }
        if self.volume.authority_withdrawal().is_some() {
            return Sample::Withdrawn;
        }
        let open = self.volume.record_window_open();
        match self.volume.authority_withdrawal() {
            Some(_) => Sample::Withdrawn,
            None if open => Sample::Open,
            None => Sample::Closed,
        }
    }
}
