//! `quiet_boot` removes a mark of the running boot once the volume's controller is proven quiet.
//!
//! Invariants:
//!
//! - PROOF-ALONE: `OwnerLock::lift_proven_boot_mark` alone removes a mark of the running boot that an earlier process left, and it consumes the certificate from `quiet::admitted`.
//! - UNDER-THE-BOUND-CLAIM: [`under_mark`] validates the host instance and boot in the mappings, then acquires the recorded entry's [`BoundClaim`] before the first controller call. The claim locks the controller's address until [`under_mark`] returns.
//! - MARK-KEPT: a refusal before the removal leaves the mark's entry unchanged. Its line ends with [`REBOOT`].
//! - ENDS-BEHIND-THE-LIFT: after the proof removes the mark, [`under_mark`] returns `Err` with the lift's line. The caller ends the start with that line, and the next start finds no mark.
//! - ENTRY-AT-THE-CALL: the mark identifies the boot. [`under_mark`] checks the `nvme` entry mapped at call time. If a release and a bind map another volume during the same boot, that volume's proof can clear the mark.
//! - STANDING-READS: mapping reads and controller calls require a mark matching the running boot's id.

use std::cell::Cell;
use std::fmt::Display;
use std::io;
use std::path::Path;

use super::disk::{BoundClaim, PortClaim};
use super::quiet::{Certificate, OnHost, Refusal, admitted};
use super::quiet_port;
use crate::bind::{
    BOOT_MARK_NAME, EniBinding, Host, Mappings, NvmeBinding, OwnerLock, SysfsKernel,
};

/// Each refusal line of [`quiet_boot`] ends with these words.
const REBOOT: &str = "reboot the host before the next start";

pub(crate) type Lift<'l> = Box<dyn FnOnce(Certificate) -> io::Result<()> + 'l>;

pub(crate) type PortLift<'l> = Box<dyn FnOnce(quiet_port::Certificate) -> io::Result<()> + 'l>;

const UNCOVERED: &str = "the certificates do not cover each function the mappings record";

#[derive(Debug)]
pub(crate) struct Proven {
    _controller: Certificate,
    _ports: Vec<quiet_port::Certificate>,
}

impl Proven {
    fn for_record(
        record: &Mappings,
        controller: Certificate,
        ports: Vec<quiet_port::Certificate>,
    ) -> Option<Self> {
        (record.eni.iter().count() == ports.len()).then_some(Self {
            _controller: controller,
            _ports: ports,
        })
    }
}

fn handed<C, R>(
    prove: impl FnOnce(Box<dyn FnOnce(C) -> io::Result<()> + '_>) -> Result<(), R>,
) -> Result<Option<C>, R> {
    let kept = Cell::new(None);
    prove(Box::new(|proof| {
        kept.set(Some(proof));
        Ok(())
    }))?;
    Ok(kept.take())
}

fn port_certificates<'f>(
    functions: impl Iterator<Item = &'f EniBinding>,
    mut prove: impl FnMut(&EniBinding, PortLift<'_>) -> Result<(), quiet_port::Refusal>,
) -> Result<Vec<quiet_port::Certificate>, String> {
    let mut certificates = Vec::new();
    for function in functions {
        let at = &function.eni.bdf;
        let proof = handed(|lift| prove(function, lift))
            .map_err(|refusal| format!("the network function at {at}: {refusal}"))?
            .ok_or_else(|| format!("the proof of the network function at {at} {UNHANDED}"))?;
        certificates.push(proof);
    }
    Ok(certificates)
}

const UNHANDED: &str = "handed on no certificate";

/// `Ahead` holds the result of [`marked_ahead`]. `Ok(true)` means the entry marks the boot supplied in `shown` as current.
#[derive(Debug, PartialEq, Eq)]
pub struct Ahead(Result<bool, String>);

/// `marked_ahead` reads the mark in the state directory at `state` against the boot in `shown`. The caller runs it before it takes the start's memory and passes the result to [`quiet_boot`].
pub fn marked_ahead(state: &Path, shown: Option<(&str, &str)>) -> Ahead {
    let read = shown.map_or(Ok(false), |(_, boot)| {
        OwnerLock::boot_mark_ahead(state, boot)
    });
    Ahead(read.map_err(|error| error.to_string()))
}

/// When the mark matches the boot in `shown`, `quiet_boot` proves the volume's controller quiet before removing the mark. `shown` contains the host instance and boot read at startup. The caller holds `lock` and calls `quiet_boot` before starting the environment.
///
/// # Errors
///
/// A refusal before mark removal preserves the entry and produces a line ending in [`REBOOT`]. When the proof removes the mark, `quiet_boot` returns `Err` with the line that reports the lift and ends the start. When `ahead` holds `Ok(true)` or `Err` and `lock.current_boot_mark(boot)` returns `None`, `quiet_boot` returns `Err` with a line that states which of the two `ahead` holds.
pub fn quiet_boot(
    host: &Host,
    lock: &OwnerLock,
    shown: Option<(&str, &str)>,
    ahead: &Ahead,
    pool: &Path,
) -> Result<(), String> {
    let kernel = &SysfsKernel;
    let controller = |entry: &NvmeBinding, lift: Lift<'_>| {
        let bdf = &entry.bdf;
        admitted(&OnHost { host, kernel, bdf }, std::thread::sleep, lift)
    };
    let port = |function: &EniBinding, lift: PortLift<'_>| {
        let bdf = &function.eni.bdf;
        quiet_port::admitted(&OnHost { host, kernel, bdf }, std::thread::sleep, lift)
    };
    under_mark(host, lock, shown, ahead, pool, controller, port)
}

/// When the mark matches the boot in `shown`, [`under_mark`] holds the recorded entry's [`BoundClaim`] and each recorded network function's [`PortClaim`] while `controller` and `port` run.
pub(crate) fn under_mark(
    host: &Host,
    lock: &OwnerLock,
    shown: Option<(&str, &str)>,
    ahead: &Ahead,
    pool: &Path,
    controller: impl FnOnce(&NvmeBinding, Lift<'_>) -> Result<(), Refusal>,
    port: impl FnMut(&EniBinding, PortLift<'_>) -> Result<(), quiet_port::Refusal>,
) -> Result<(), String> {
    let Some((instance, boot)) = shown else {
        return Ok(());
    };
    let Some(standing) = lock.current_boot_mark(boot) else {
        return match &ahead.0 {
            Ok(false) => Ok(()),
            Ok(true) => Err(format!(
                "{BOOT_MARK_NAME} held this boot's id before this start took its memory and is gone under \
                 the owner lock: a lift removed it behind that memory, so this start ends here; the next \
                 start goes on"
            )),
            Err(error) => Err(format!(
                "{BOOT_MARK_NAME} did not read before this start took its memory ({error}), and no mark of \
                 this boot stands under the owner lock: this start ends here; the next start reads the \
                 mark again"
            )),
        };
    };
    let stands = match lock.held_standing(pool) {
        Ok(standing) if standing.held.is_empty() => String::new(),
        Ok(standing) => {
            format!("; {standing} and stay while the pool stays mounted and the files are left")
        }
        Err(error) => format!(
            "; what stands of this owner's memory under {} did not read: {error}",
            pool.display()
        ),
    };
    let refused = |why: &dyn Display| {
        format!(
            "{BOOT_MARK_NAME} holds this boot's id: a process may have taken this state directory's device in \
             this boot, and no proof of a quiet controller lifts the mark: {why}{stands}; {REBOOT}"
        )
    };
    let mappings = lock
        .mappings()
        .map_err(|error| refused(&format_args!("the mappings: {error:?}")))?;
    mappings.check_current(instance, boot).map_err(|other| {
        refused(&format_args!(
            "the mappings are not this host's from this boot: {other:?}"
        ))
    })?;
    let Some(entry) = mappings.nvme.as_ref() else {
        return Err(refused(&"the mappings record no volume"));
    };
    let Some(recorded) = mappings.marks.nvme else {
        let unmarked = "the mapped device entry carries no mark of the instance its bind bound";
        return Err(refused(&unmarked));
    };
    let _claim = BoundClaim::acquire(host, entry, Some(recorded))
        .map_err(|error| refused(&format_args!("the bound claim: {error:?}")))?;
    let _port_claims = (mappings.eni.iter())
        .map(|function| PortClaim::acquire(host, function, mappings.marks.eni))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
            refused(&format_args!(
                "the network function's bound claim: {error:?}"
            ))
        })?;
    let proof = handed(|lift| controller(entry, lift))
        .map_err(|refusal| refused(&refusal))?
        .ok_or_else(|| refused(&format_args!("the controller's proof {UNHANDED}")))?;
    let ports = port_certificates(mappings.eni.iter(), port).map_err(|why| refused(&why))?;
    let lifted = match ports.len() {
        0 => {
            "the proof of a quiet controller lifted it: this start took its memory ahead of the proof"
        }
        _ => {
            "the proofs of a quiet controller and of each recorded network function lifted it: this start \
             took its memory ahead of the proofs"
        }
    };
    let proven = Proven::for_record(&mappings, proof, ports).ok_or_else(|| refused(&UNCOVERED))?;
    lock.lift_proven_boot_mark(standing, boot, proven)
        .map_err(|error| refused(&format_args!("the mark's removal: {error}")))?;
    Err(format!(
        "{BOOT_MARK_NAME} held this boot's id, and {lifted} and ends here; the next start goes on"
    ))
}

#[cfg(test)]
#[path = "marked_start_tests.rs"]
mod tests;
