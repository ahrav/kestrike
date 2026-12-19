//! One reservation command through a command table, to its end.

use std::time::Duration;

use super::super::super::disk::SpdkDisk;
use super::super::super::native::Native;
use super::super::PATIENCE;
use crate::storage::{
    CommandTable, CommandToken, DeviceStatus, Refusal, ReportError, ReservationCommand, Terminal,
};

/// How a reservation command a run waited for ended.
pub(super) struct Awaited<'a> {
    /// The command's status and, for a Report the driver's identity check refused, that refusal; `None` where the
    /// table lost its device or [`PATIENCE`] passed on the run's clock before the command ended.
    pub(super) end: Option<(DeviceStatus, Option<ReportError>)>,
    /// The terminals of other commands the polls delivered, in delivery order.
    pub(super) others: Vec<Terminal<'a>>,
}

/// Submits `command` through `table` as its `ordinal`-th reservation command and polls until the command ends.
///
/// # Errors
///
/// The table's refusal of the submit, with nothing submitted.
pub(super) fn awaited<'a, N: Native>(
    table: &mut CommandTable<'a, SpdkDisk<'_, N>>,
    command: ReservationCommand,
    ordinal: u64,
    clock: &mut dyn FnMut() -> Duration,
) -> Result<(CommandToken, Awaited<'a>), Refusal> {
    let token = table.submit_reservation(command, ordinal)?;
    let started = clock();
    let mut out = Vec::with_capacity(usize::from(table.report().depth));
    let mut others = Vec::new();
    let (mut ended, mut end) = (false, None);
    loop {
        table.poll(&mut out);
        for terminal in out.drain(..) {
            match terminal {
                Terminal::Reservation {
                    token: named,
                    status,
                    report_error,
                } if named == token => {
                    ended = true;
                    end = status.map(|status| (status, report_error));
                }
                other => others.push(other),
            }
        }
        if ended || table.lost() || clock().saturating_sub(started) > PATIENCE {
            return Ok((token, Awaited { end, others }));
        }
    }
}
