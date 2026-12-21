//! The SPDK driver's effective limits, derived from the namespace and the
//! I/O qpair's native capacity before any command is accepted.

use super::super::config::IO_UNIT;

/// Largest command the driver issues.
pub(crate) const MAX_COMMAND: u32 = 256 << 10;

/// The completion headroom of a PCIe qpair of `entries` entries.
#[inline]
pub(crate) fn completion_cap(entries: u32) -> u32 {
    (entries / 4).clamp(1, 128)
}

/// Whether `sector_size` divides [`IO_UNIT`]; `divides_unit(0)` returns `false`.
pub(crate) fn divides_unit(sector_size: u32) -> bool {
    (IO_UNIT as u32).is_multiple_of(sector_size)
}

/// What SPDK reports for the selected namespace and qpair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamespaceFacts {
    pub(crate) active: bool,
    pub(crate) sector_size: u32,
    pub(crate) sectors: u64,
    pub(crate) metadata_size: u32,
    pub(crate) protection_type: u32,
    /// The namespace's largest transfer in bytes.
    pub(crate) max_transfer: u32,
    /// The optimal I/O boundary in sectors; SPDK splits a command at it. Zero for none.
    pub(crate) boundary: u32,
    /// The controller's configured I/O queue size, in entries.
    pub(crate) max_queue_size: u32,
}

/// The limits the driver enforces and the qpair sizing that backs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(crate) sector_size: u32,
    /// `log2(sector_size)`: the sector size divides 4 KiB, so it is a power of
    /// two and a byte offset or length becomes sectors by this shift.
    pub(crate) sector_shift: u32,
    pub(crate) capacity: u64,
    /// Largest command in bytes: a positive [`IO_UNIT`] multiple, at most [`MAX_COMMAND`].
    pub(crate) transfer: u32,
    /// Commands the driver keeps accepted at once.
    pub(crate) depth: u32,
    pub(crate) io_queue_size: u32,
    pub(crate) io_queue_requests: u32,
}

/// Why a namespace or qpair cannot back the driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitsError {
    Inactive,
    /// The namespace carries metadata or protection information.
    Formatted,
    /// The sector size is zero or does not divide 4 KiB.
    SectorSize(u32),
    /// The capacity is below 4 KiB or overflows `u64`.
    ZeroCapacity,
    /// The largest transfer is zero, not sector-aligned, or below 4 KiB.
    Transfer(u32),
    /// The qpair cannot hold one command's trackers, or the requested depth is zero.
    Depth,
}

#[cfg(test)]
thread_local! {
    /// When `SPLIT_AT_GRANT` is true, [`NamespaceFacts::limits`] uses [`MAX_COMMAND`] bytes even when the
    /// namespace grants fewer, and [`children`] returns upper bounds on tracker and request counts for that command.
    pub(crate) static SPLIT_AT_GRANT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`children`] returns upper bounds on tracker and request counts, respectively, for one command of `transfer`
/// bytes on a namespace whose largest transfer is `grant` bytes and whose boundary is `boundary` bytes, zero for
/// none.
///
/// SPDK cuts a command at each boundary it crosses, into at most `ceil(transfer / boundary) + 1` pieces, and cuts
/// a piece, or a command that crosses no boundary, into runs of at most `grant` bytes when it is longer than
/// `grant`. Each run that reaches the device holds a tracker and a request. A command that SPDK cuts holds one
/// more request, and so does each piece cut into runs. The pieces' lengths sum to `transfer`, so their runs number
/// at most `ceil(transfer / grant) + pieces - 1`.
///
/// For a power-of-two `boundary`, `lba & (boundary - 1)` gives the offset within a boundary interval.
pub(crate) fn children(transfer: u32, grant: u32, boundary: u64) -> (u32, u32) {
    let narrowed = |count: u64| u32::try_from(count).unwrap_or(u32::MAX);
    let runs = u64::from(transfer).div_ceil(u64::from(grant.max(1)));
    if boundary == 0 {
        let requests = if runs > 1 { runs + 1 } else { 1 };
        return (narrowed(runs), narrowed(requests));
    }
    let pieces = u64::from(transfer).div_ceil(boundary) + 1;
    let longest = u64::from(transfer).min(boundary);
    let trackers = runs + pieces - 1;
    let requests = if longest > u64::from(grant) {
        (1 + pieces).saturating_add(trackers)
    } else {
        1 + pieces
    };
    (narrowed(trackers), narrowed(requests))
}

impl NamespaceFacts {
    /// Derives the limits for `requested` outstanding commands.
    ///
    /// [`NamespaceFacts::limits`] uses the per-command upper bounds from [`children`] to cap depth, so every
    /// accepted command
    /// fits the PCIe qpair's trackers and the request pool. The qpair keeps
    /// [`completion_cap`] entries as completion headroom, so it has that many
    /// fewer trackers than entries.
    ///
    /// # Errors
    ///
    /// In this order: `Inactive`, `Formatted`, `SectorSize`, `ZeroCapacity`, `Transfer`, `Depth`.
    pub(crate) fn limits(&self, requested: u32) -> Result<Limits, LimitsError> {
        let unit = IO_UNIT as u32;
        if !self.active {
            return Err(LimitsError::Inactive);
        }
        if self.metadata_size != 0 || self.protection_type != 0 {
            return Err(LimitsError::Formatted);
        }
        if !divides_unit(self.sector_size) {
            return Err(LimitsError::SectorSize(self.sector_size));
        }
        let capacity = self
            .sectors
            .checked_mul(u64::from(self.sector_size))
            .ok_or(LimitsError::ZeroCapacity)?;
        if capacity < u64::from(unit) {
            return Err(LimitsError::ZeroCapacity);
        }
        if self.max_transfer == 0 || !self.max_transfer.is_multiple_of(self.sector_size) {
            return Err(LimitsError::Transfer(self.max_transfer));
        }
        let cut = self.max_transfer.min(MAX_COMMAND) / unit * unit;
        if cut == 0 {
            return Err(LimitsError::Transfer(self.max_transfer));
        }
        #[cfg(test)]
        let transfer = match SPLIT_AT_GRANT.with(std::cell::Cell::get) {
            true => MAX_COMMAND,
            false => cut,
        };
        #[cfg(not(test))]
        let transfer = cut;
        let boundary = u64::from(self.boundary) * u64::from(self.sector_size);
        let (trackers_per, requests_per) = children(transfer, self.max_transfer, boundary);
        let trackers =
            self.max_queue_size - completion_cap(self.max_queue_size).min(self.max_queue_size);
        let depth = requested.min(trackers / trackers_per);
        if depth == 0 {
            return Err(LimitsError::Depth);
        }
        Ok(Limits {
            sector_size: self.sector_size,
            sector_shift: self.sector_size.trailing_zeros(),
            capacity: capacity / u64::from(unit) * u64::from(unit),
            transfer,
            depth,
            io_queue_size: self.max_queue_size,
            io_queue_requests: depth.saturating_mul(requests_per),
        })
    }
}
