//! A device of the cell's rig with no volume attached: whole units read and written one command at a time through the
//! product's command table.
//!
//! Invariants:
//!
//! - DRIVER-STOPS: [`Medium::ended`] takes the driver back from the table and stops it. A table that does not come
//!   to rest inside the rig's patience is contained with its driver, and the stop is then unproven.
//! - ONE-COMMAND: a command is submitted behind the terminal of the one ahead of it, so a command that did not end
//!   is the medium's last.
//!   Under reservation limits the table's depth is one above their commands, since a table refuses a depth they reach.

super::binding::head_form! {
use std::time::Instant;

use super::owner::{CellRig, Cut, variant};
use crate::storage::recovery::{Area, Probe, Probed, Slot, probe};
use crate::storage::{
    CommandTable, DeviceRange, Disk, EngineBudget, IO_UNIT, PersistenceProfile, PoolKind,
    QuiesceProgress, Terminal,
};

pub(crate) const UNIT: u64 = IO_UNIT as u64;

pub(crate) struct Medium<'r, 'a, R: CellRig<'a>> {
    rig: &'r mut R,
    table: CommandTable<'a, R::Disk>,
    /// The bytes of one read.
    span: u64,
}

impl<'r, 'a, R: CellRig<'a>> Medium<'r, 'a, R> {
    /// Starts a driver of `rig`. The driver's connect disables a controller that it finds enabled, ahead of its first
    /// command. One that it finds disabled it only enables, so this call alone shows no end of an earlier owner's
    /// commands.
    ///
    /// # Errors
    ///
    /// The cut of the driver's start, or of a table that does not stand over it, with that of the driver's stop.
    pub(crate) fn over(rig: &'r mut R) -> Result<Self, Cut> {
        let disk = rig.driver().map_err(Cut::from)?;
        let arena = rig.arena();
        let depth = disk.reservation_limits().map_or(2, |limits| {
            u16::try_from(limits.commands().saturating_add(1)).unwrap_or(u16::MAX)
        });
        let table = CommandTable::new(disk, arena, depth, &mut EngineBudget::new(usize::MAX));
        let table = match table {
            Ok(table) => table,
            Err((error, disk)) => {
                return Err(Cut::new(format!("table {error:?}")).behind(rig.stop_driver(disk)));
            }
        };
        let buffer = arena.report(PoolKind::ReadResponse).buffer_len;
        let span = u64::from(table.geometry().max_transfer().min(buffer)) / UNIT * UNIT;
        let medium = Self { rig, table, span };
        match span {
            0 => Err(Cut::new("a command holds no whole unit").behind(medium.ended())),
            _ => Ok(medium),
        }
    }

    /// The units of the device below the rig's cap.
    pub(crate) fn units(&self) -> u64 {
        self.rig.cap() / UNIT
    }

    /// The metadata area of `units` prefix units under the driver's own facts.
    ///
    /// # Errors
    ///
    /// The refusal of the profile or of the area.
    pub(crate) fn area(&self, units: u64) -> Result<Area, String> {
        let facts = self.table.attach_facts().ok_or("no attach facts")?;
        let profile = PersistenceProfile::derive(facts).map_err(|why| format!("{why:?}"))?;
        super::binding::area(profile, units, facts).map_err(|why| format!("{why:?}"))
    }

    /// Root slots A and B of `area`, each decoded from its own block by the product's probe. No other block of the root
    /// area is read.
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read).
    pub(crate) fn roots(&mut self, area: &Area) -> Result<[Probed; 2], String> {
        let unit = u64::from(area.layout().unit);
        let mut probed = |slot: Slot| -> Result<Probed, String> {
            let block = self.read(slot.block() * unit, unit)?;
            let crc = crate::storage::record::Crc32c::detect();
            // Without `wide` the probe asks for no further block.
            Ok(match probe(crc, area, &block, slot, false) {
                Probe::Decoded(decoded) => Some(decoded),
                Probe::Read(_) => None,
            })
        };
        Ok([probed(Slot::A)?, probed(Slot::B)?])
    }

    /// The `len` bytes of the device from `start`, both whole units.
    ///
    /// # Errors
    ///
    /// The read that failed, with its cause.
    pub(crate) fn read(&mut self, start: u64, len: u64) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        for at in (start..start + len).step_by(self.span as usize) {
            let part = self.span.min(start + len - at) as u32;
            let read = self.part(at, part);
            bytes.extend(read.map_err(|why| format!("the read of {at}+{part}: {why}"))?);
        }
        Ok(bytes)
    }

    fn part(&mut self, at: u64, len: u32) -> Result<Vec<u8>, String> {
        let range = DeviceRange::new(at, len).map_err(|error| variant(&error))?;
        let buffer = self.rig.arena().acquire(PoolKind::ReadResponse);
        let buffer = buffer.map_err(|error| format!("buffer {error:?}"))?;
        (self.table.submit_read(buffer, range))
            .map_err(|rejected| format!("refused {:?}", rejected.refusal))?;
        match self.done()? {
            Terminal::Read { done, .. } if done.bytes().len() == len as usize => {
                Ok(done.bytes().to_vec())
            }
            other => Err(ending(&other)),
        }
    }

    /// Writes `bytes`, one unit, at `at`.
    ///
    /// # Errors
    ///
    /// The write's cause. Behind an error the unit holds its earlier bytes, `bytes` or a part of them.
    pub(crate) fn write(&mut self, at: u64, bytes: &[u8; IO_UNIT]) -> Result<(), String> {
        let wrote = self.wrote(at, bytes);
        wrote.map_err(|why| format!("the write of {at}+{IO_UNIT}: {why}"))
    }

    fn wrote(&mut self, at: u64, bytes: &[u8; IO_UNIT]) -> Result<(), String> {
        let range = DeviceRange::new(at, IO_UNIT as u32).map_err(|error| variant(&error))?;
        let buffer = self.rig.arena().acquire(PoolKind::ReceiveWrite);
        let mut buffer = buffer.map_err(|error| format!("buffer {error:?}"))?;
        buffer.bytes_mut()[..IO_UNIT].copy_from_slice(bytes);
        (self.table.submit_write(buffer, range))
            .map_err(|rejected| format!("refused {:?}", rejected.refusal))?;
        match self.done()? {
            Terminal::Written { .. } => Ok(()),
            other => Err(ending(&other)),
        }
    }

    /// The terminal of the one command that is out, inside the rig's patience.
    fn done(&mut self) -> Result<Terminal<'a>, String> {
        let mut out = Vec::with_capacity(2);
        let (rig, table) = (&mut *self.rig, &mut self.table);
        let done = waited::<R, _>(|| {
            rig.service();
            table.poll(&mut out);
            out.pop()
        });
        done.ok_or_else(|| "unfinished".to_owned())
    }

    /// Stops the driver.
    ///
    /// # Errors
    ///
    /// The cut of the driver's stop, and an unproven one for a table that did not come to rest.
    pub(crate) fn ended(self) -> Result<(), Cut> {
        let Self { rig, table, .. } = self;
        let mut table = match table.release_idle() {
            Ok(disk) => return rig.stop_driver(disk),
            Err(table) => table,
        };
        // Room for the terminal of the one command that can be out: with none the table makes no pick and delivers no
        // record of a stopped driver, so it never comes to rest.
        let mut out = Vec::with_capacity(1);
        waited::<R, _>(|| {
            rig.service();
            out.clear();
            matches!(table.quiesce(&mut out), QuiesceProgress::Quiesced(_)).then_some(())
        });
        out.clear();
        match table.release_idle() {
            Ok(disk) => rig.stop_driver(disk),
            Err(table) => {
                rig.contain(table);
                Err(Cut::unproven("the command table did not come to rest"))
            }
        }
    }
}

fn waited<'a, R: CellRig<'a>, T>(mut attempt: impl FnMut() -> Option<T>) -> Option<T> {
    let (begun, mut polls) = (Instant::now(), 0);
    while R::PATIENCE.allows(polls, begun.elapsed()) {
        if let Some(done) = attempt() {
            return Some(done);
        }
        polls += 1;
    }
    None
}

fn ending(terminal: &Terminal<'_>) -> String {
    match terminal {
        Terminal::Failed {
            failure, status, ..
        } => format!("failed {failure:?} {status:?}"),
        other => variant(other),
    }
}
}
