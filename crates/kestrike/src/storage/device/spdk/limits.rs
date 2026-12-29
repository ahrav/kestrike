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
    /// The optimal I/O boundary in sectors; zero for none. SPDK reads a command's place inside the boundary from
    /// its first sector under the bit mask `boundary - 1` and splits the command where that place plus its
    /// length passes the boundary.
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
    pub(crate) commands: u32,
    pub(crate) io_queue_size: u32,
    pub(crate) io_queue_requests: u32,
    pub(crate) boundary: u32,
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
    /// The optimal I/O boundary, in sectors, is neither zero nor a power of two. SPDK's mask then ends a
    /// command's pieces at other sectors than the boundary's multiples, and a command can split into more child
    /// requests than the depth counts trackers for.
    Boundary(u32),
    /// The largest transfer is zero, not sector-aligned, or below 4 KiB.
    Transfer(u32),
    /// The qpair cannot hold one command's trackers, or the requested depth is zero.
    Depth,
    /// A slice's base and length must be multiples of 4 KiB, and its length must be positive.
    SliceUnits,
    /// A slice must end at or below the capacity.
    SliceEnd,
    /// For a nonzero `base`, `on` returns `SliceBase(grain)` when `off_grain(base)` reports misalignment with
    /// `Some(grain)`.
    SliceBase(u64),
}

/// The part of its namespace a driver serves: `length` bytes from namespace byte `base`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    pub base: u64,
    pub length: u64,
}

impl Slice {
    pub(crate) fn whole(capacity: u64) -> Self {
        Self {
            base: 0,
            length: capacity,
        }
    }

    /// After the unit and capacity checks pass, `on` calls `off_grain(base)` only for a nonzero `base`.
    ///
    /// # Errors
    ///
    /// In this order: `SliceUnits`, `SliceEnd`, `SliceBase`.
    pub(crate) fn on(
        self,
        capacity: u64,
        off_grain: impl FnOnce(u64) -> Option<u64>,
    ) -> Result<Self, LimitsError> {
        let unit = IO_UNIT as u64;
        let Self { base, length } = self;
        if length == 0 || !base.is_multiple_of(unit) || !length.is_multiple_of(unit) {
            return Err(LimitsError::SliceUnits);
        }
        if base.checked_add(length).is_none_or(|end| end > capacity) {
            return Err(LimitsError::SliceEnd);
        }
        match (base != 0).then(|| off_grain(base)).flatten() {
            Some(grain) => Err(LimitsError::SliceBase(grain)),
            None => Ok(self),
        }
    }

    /// For the slice-relative byte range `start..end`, `place` returns the namespace offset `Some(base + start)`
    /// when `start <= end <= length` and `base + length` fits in `u64`; otherwise, `place` returns `None`.
    #[cfg(test)]
    pub(crate) fn place(self, start: u64, end: u64) -> Option<u64> {
        super::place::place(self.base, self.length, start, end)
    }
}

impl Limits {
    pub(crate) fn over(mut self, requested: u32, pairs: u32) -> Self {
        self.depth = requested.min(self.commands.saturating_mul(pairs));
        self
    }
}

impl NamespaceFacts {
    /// Derives the limits for `requested` outstanding commands.
    ///
    /// A nonzero boundary that passes is a power of two, so SPDK's mask
    /// `boundary - 1` splits a command at the boundary's multiples: into at
    /// most `ceil(transfer / boundary) + 1` child requests, each holding a
    /// tracker, plus its parent request. The depth is capped so every
    /// accepted command fits the PCIe qpair's trackers and the request pool.
    /// The qpair keeps [`completion_cap`] entries as completion headroom, so
    /// it has that many fewer trackers than entries.
    ///
    /// # Errors
    ///
    /// In this order: `Inactive`, `Formatted`, `SectorSize`, `ZeroCapacity`, `Boundary`, `Transfer`,
    /// `Depth`.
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
        if self.boundary != 0 && !self.boundary.is_power_of_two() {
            return Err(LimitsError::Boundary(self.boundary));
        }
        if self.max_transfer == 0 || !self.max_transfer.is_multiple_of(self.sector_size) {
            return Err(LimitsError::Transfer(self.max_transfer));
        }
        let transfer = self.max_transfer.min(MAX_COMMAND) / unit * unit;
        if transfer == 0 {
            return Err(LimitsError::Transfer(self.max_transfer));
        }
        let (trackers_per, requests_per) =
            match u64::from(self.boundary) * u64::from(self.sector_size) {
                0 => (1, 1),
                bytes => {
                    let children =
                        u32::try_from(u64::from(transfer).div_ceil(bytes) + 1).unwrap_or(u32::MAX);
                    (children, children.saturating_add(1))
                }
            };
        let trackers =
            self.max_queue_size - completion_cap(self.max_queue_size).min(self.max_queue_size);
        let commands = trackers / trackers_per;
        let depth = requested.min(commands);
        if depth == 0 {
            return Err(LimitsError::Depth);
        }
        Ok(Limits {
            sector_size: self.sector_size,
            sector_shift: self.sector_size.trailing_zeros(),
            capacity: capacity / u64::from(unit) * u64::from(unit),
            transfer,
            depth,
            commands,
            io_queue_size: self.max_queue_size,
            io_queue_requests: depth.saturating_mul(requests_per),
            boundary: self.boundary,
        })
    }
}
