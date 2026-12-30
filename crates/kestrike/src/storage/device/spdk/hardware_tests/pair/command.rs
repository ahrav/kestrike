//! One reservation command through a command table, to its end, and the table it goes through.

use std::time::Duration;

use super::super::super::disk::SpdkDisk;
use super::super::super::native::Native;
use super::super::PATIENCE;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, CommandTable, CommandToken, DeviceStatus, Disk, EngineBudget, Refusal,
    ReportError, ReservationCommand, TableError, Terminal,
};

/// How a reservation command a run waited for ended.
pub(super) struct Awaited<'a> {
    /// The command's status and, for a Report the driver's identity check refused, that refusal; `None` where the
    /// command ended with no status, the table lost its device or [`PATIENCE`] passed on the run's clock before
    /// the command ended.
    pub(super) end: Option<(DeviceStatus, Option<ReportError>)>,
    /// Whether the wait ended ahead of the command's terminal, which a later poll or the stop still delivers.
    pub(super) pending: bool,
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
            let pending = !ended;
            return Ok((
                token,
                Awaited {
                    end,
                    pending,
                    others,
                },
            ));
        }
    }
}

/// A driver whose command table was refused: the refusal, and the driver, still attached.
pub(super) struct Untabled<'l, N: Native> {
    pub(super) error: TableError,
    pub(super) disk: SpdkDisk<'l, N>,
}

/// A command table over `disk` at the depth its attach granted, which is the configured depth or fewer where the
/// queue holds fewer commands: a table deeper than the queue is refused.
///
/// # Errors
///
/// The table's refusal with the driver back, still attached, for the caller's stop and detach.
pub(super) fn tabled<'a, 'l, N: Native>(
    disk: SpdkDisk<'l, N>,
    arena: &'a BufferArena<TestPlatform>,
) -> Result<CommandTable<'a, SpdkDisk<'l, N>>, Box<Untabled<'l, N>>> {
    let depth = u16::try_from(disk.geometry().queue_depth).unwrap_or(u16::MAX);
    CommandTable::new(disk, arena, depth, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, disk)| Box::new(Untabled { error, disk }))
}
