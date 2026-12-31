//! `quiet_boot` removes a mark of the running boot after it proves the volume's controller and each recorded network function quiet.
//!
//! Invariants:
//!
//! - PROOF-ALONE: `OwnerLock::lift_proven_boot_mark` alone removes a mark of the running boot that an earlier process left, and it consumes the certificate from `quiet::admitted`.
//! - UNDER-THE-BOUND-CLAIM: [`under_mark`] validates the host instance and boot in the mappings, then acquires the recorded entry's [`BoundClaim`] before the first controller call. The claim locks the controller's address until [`under_mark`] returns.
//! - MARK-KEPT: a refusal before the removal leaves the mark's entry unchanged. Its line ends with [`REBOOT`].
//! - HELD-BEHIND-A-FAILED-REMOVAL: a removal that fails behind the proofs can leave the mark's name linking nothing or another file, so its line says that the name held this boot's id and that the proofs passed, carries the removal's refusal and ends with [`REBOOT`].
//! - ENDS-BEHIND-THE-LIFT: after the proof removes the mark, [`under_mark`] returns `Err` with the lift's line. The caller ends the start with that line, and the next start finds no mark.
//! - ENTRY-AT-THE-CALL: the mark identifies the boot. [`under_mark`] checks the `nvme` entry mapped at call time. If a release and a bind map another volume during the same boot, that volume's proof can clear the mark.
//! - STANDING-READS: mapping reads and controller calls require a mark matching the running boot's id.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt::Display;
use std::io;
use std::path::Path;
use std::time::Duration;

use super::disk::{BoundClaim, PortClaim};
use super::quiet::{self, Certificate, Controller, OnHost, Refusal};
use super::quiet_port;
use crate::bind::{
    BOOT_MARK_NAME, EniBinding, Host, InstanceMark, Mappings, MappingsError, OwnerLock,
    SysfsKernel, recorded_owners,
};
use crate::native::Unopened;

/// Each refusal line of [`quiet_boot`] ends with these words.
const REBOOT: &str = "reboot the host before the next start";

/// The time of the act that an owner's directory asks for beside the reboot: a boot alone changes neither a record
/// that no start serves nor an entry that is no directory, so the next kill's lift would be refused for it again.
const BEHIND_THE_REBOOT: &str = "behind the reboot and ahead of the next start";

#[derive(Debug)]
pub(crate) struct Quieted {
    address: String,
    mark: InstanceMark,
    _proof: Certificate,
}

pub(crate) type Lift<'l> = Box<dyn FnOnce(Quieted) -> io::Result<()> + 'l>;

pub(crate) type PortLift<'l> = Box<dyn FnOnce(quiet_port::Certificate) -> io::Result<()> + 'l>;

const UNCOVERED: &str = "the certificates do not cover each function the mappings record";

#[derive(Debug)]
pub(crate) struct Proven {
    _controller: Quieted,
    _ports: Vec<quiet_port::Certificate>,
}

impl Proven {
    fn for_record(
        record: &Mappings,
        cards: &[Card],
        controller: Quieted,
        ports: Vec<quiet_port::Certificate>,
    ) -> Option<Self> {
        let nvme = record.nvme.as_ref().zip(record.marks.nvme);
        let quieted = nvme.is_some_and(|(entry, mark)| {
            (entry.bdf.as_str(), mark) == (controller.address.as_str(), controller.mark)
        });
        let each = record.eni.iter().all(|function| {
            let (at, mark) = (&function.eni.bdf, record.marks.eni);
            mark.is_some_and(|mark| ports.iter().any(|port| port.names(at, mark)))
        });
        let owners = cards.iter().all(|card| {
            let at = &card.function.eni.bdf;
            ports.iter().any(|port| port.names(at, card.mark))
        });
        let none_over = record.eni.iter().count() + cards.len() == ports.len();
        (quieted && each && owners && none_over).then_some(Self {
            _controller: controller,
            _ports: ports,
        })
    }
}

pub(crate) struct Card {
    owner: u32,
    function: EniBinding,
    mark: InstanceMark,
    _claim: PortClaim,
}

struct Cards {
    functions: Vec<Card>,
    _locks: Vec<OwnerLock>,
}

/// The network function of each owner below the root: of each `owner.<k>` that holds a record, whatever the pool shows
/// of its files, and of each range that the pool shows, whose owner then has to hold one.
fn cards(
    host: &Host,
    lock: &OwnerLock,
    pool: &Path,
    root: &Mappings,
    shown: (&str, &str),
) -> Result<Cards, String> {
    let ranges = lock.earlier_ranges(pool).map_err(|error| {
        let pool = pool.display();
        format!("the ranges of this state directory's earlier starts under {pool}: {error}")
    })?;
    let recorded = recorded_owners(lock).map_err(|error| {
        let act = match error.kind() {
            io::ErrorKind::NotADirectory => format!("; {BEHIND_THE_REBOOT}, remove that entry"),
            _ => String::new(),
        };
        format!("the owners' records below this state directory did not list: {error}{act}")
    })?;
    let owners: BTreeSet<u32> = ranges.into_iter().chain(recorded).collect();
    let (mut functions, mut locks) = (Vec::<Card>::new(), Vec::new());
    let first = root.eni.as_ref().zip(root.marks.eni);
    for owner in owners {
        let state = lock.state_dir().join(format!("owner.{owner}"));
        let lacked = |what: &dyn Display| format!("owner {owner} of the earlier process: {what}");
        let held = OwnerLock::acquire_below(lock.directory(), &state, false).map_err(|error| {
            let state = state.display();
            lacked(&format_args!(
                "the lock of its state directory {state}: {error}"
            ))
        })?;
        let record = held
            .mappings()
            .map_err(|error| lacked(&format_args!("its mappings: {error:?}")))?;
        record.check_current(shown.0, shown.1).map_err(|other| {
            let act = match other {
                MappingsError::Boot => format!(
                    "; {BEHIND_THE_REBOOT}, release {} where the next start serves no owner {owner}",
                    state.display()
                ),
                _ => String::new(),
            };
            lacked(&format_args!(
                "its mappings are not this host's from this boot: {other:?}{act}"
            ))
        })?;
        let Some(function) = record.eni else {
            return Err(lacked(&"its mappings record no network function"));
        };
        let at = function.eni.bdf.clone();
        let Some(mark) = record.marks.eni else {
            return Err(lacked(&format_args!(
                "its network function at {at} carries no mark of the instance its bind bound"
            )));
        };
        locks.push(held);
        let named =
            |other: &EniBinding, stated: InstanceMark| other.eni.bdf == at && stated == mark;
        let claimed = functions
            .iter()
            .any(|card| named(&card.function, card.mark));
        if claimed || first.is_some_and(|(function, stated)| named(function, stated)) {
            continue;
        }
        let claim = PortClaim::acquire(host, &function, Some(mark)).map_err(|error| {
            lacked(&format_args!(
                "the bound claim of its network function at {at}: {error:?}"
            ))
        })?;
        functions.push(Card {
            owner,
            function,
            mark,
            _claim: claim,
        });
    }
    Ok(Cards {
        functions,
        _locks: locks,
    })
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

#[derive(Clone, Copy)]
pub(crate) struct Bound<'a> {
    host: &'a Host,
    bdf: &'a str,
    mark: InstanceMark,
}

impl<'a> Bound<'a> {
    pub(crate) fn on<F>(self, function: impl FnOnce(&'a str) -> F) -> Unexchanged<'a, F> {
        Unexchanged {
            function: function(self.bdf),
            bound: self,
        }
    }
}

pub(crate) struct Unexchanged<'a, F> {
    function: F,
    bound: Bound<'a>,
}

impl<F: Controller> Unexchanged<'_, F> {
    pub(crate) fn admitted(
        &self,
        pause: impl FnMut(Duration),
        lift: impl FnOnce(Quieted) -> io::Result<()>,
    ) -> Result<(), Refusal> {
        let Bound { bdf, mark, .. } = self.bound;
        let address = bdf.to_owned();
        quiet::admitted(self, pause, |proof| {
            lift(Quieted {
                address,
                mark,
                _proof: proof,
            })
        })
    }
}

impl<F: Controller> Controller for Unexchanged<'_, F> {
    type Config = F::Config;
    type Registers = F::Registers;

    fn config(&self) -> io::Result<F::Config> {
        self.function.config()
    }

    fn registers(&self) -> Result<F::Registers, Unopened> {
        let opened = self.function.registers()?;
        let Bound { host, bdf, mark } = self.bound;
        match host.instance_mark(bdf) == Some(mark) {
            true => Ok(opened),
            false => Err(Unopened::Exchanged),
        }
    }
}

fn port_certificates<'f>(
    functions: impl Iterator<Item = (&'f EniBinding, InstanceMark)>,
    mut prove: impl FnMut(&EniBinding, InstanceMark, PortLift<'_>) -> Result<(), quiet_port::Refusal>,
) -> Result<Vec<quiet_port::Certificate>, String> {
    let mut certificates = Vec::new();
    for (function, mark) in functions {
        let at = &function.eni.bdf;
        let proof = handed(|lift| prove(function, mark, lift))
            .map_err(|refusal| format!("the network function at {at}: {refusal}"))?
            .ok_or_else(|| format!("the proof of the network function at {at} {UNHANDED}"))?;
        certificates.push(proof);
    }
    Ok(certificates)
}

const UNHANDED: &str = "handed on no certificate";

/// What a start knows of the mark from ahead of its lock.
#[derive(Debug, PartialEq, Eq)]
pub enum Ahead {
    /// The result of [`marked_ahead`]. `Ok(true)` means the entry marks the boot supplied in `shown` as current.
    Read(Result<bool, String>),
    /// The start takes no memory ahead of its lock, as one of several owners, so no lift can have removed the mark
    /// behind such memory.
    Untaken,
}

/// `marked_ahead` reads the mark in the state directory at `state` against the boot in `shown`. The caller runs it before it takes the start's memory and passes the result to [`quiet_boot`].
pub fn marked_ahead(state: &Path, shown: Option<(&str, &str)>) -> Ahead {
    let unread = || Err("the host's instance and boot did not read".to_owned());
    Ahead::Read(shown.map_or_else(unread, |(_, boot)| {
        OwnerLock::boot_mark_ahead(state, boot).map_err(|error| error.to_string())
    }))
}

/// When the mark matches the boot in `shown`, `quiet_boot` proves the volume's controller quiet before removing the mark. `shown` contains the host instance and boot read at startup. The caller holds `lock` and calls `quiet_boot` before starting the environment.
///
/// # Errors
///
/// A refusal before mark removal preserves the entry and produces a line ending in [`REBOOT`]. When the proofs pass and the removal fails, `quiet_boot` returns `Err` with a line that says what the mark's name held, carries the removal's refusal and ends in [`REBOOT`]. When the proof removes the mark, `quiet_boot` returns `Err` with the line that reports the lift and ends the start. When `ahead` holds `Ok(true)` or `Err` and `lock.current_boot_mark(boot)` returns `None`, `quiet_boot` returns `Err` with a line that states which of the two `ahead` holds.
pub fn quiet_boot(
    host: &Host,
    lock: &OwnerLock,
    shown: Option<(&str, &str)>,
    ahead: &Ahead,
    pool: &Path,
) -> Result<(), String> {
    let kernel = &SysfsKernel;
    let controller = |bound: Bound<'_>, lift: Lift<'_>| {
        let function = bound.on(|bdf| OnHost { host, kernel, bdf });
        function.admitted(std::thread::sleep, lift)
    };
    let port = |function: &EniBinding, mark: InstanceMark, lift: PortLift<'_>| {
        let bdf = &function.eni.bdf;
        let function = OnHost { host, kernel, bdf };
        quiet_port::admitted(&function, mark, std::thread::sleep, lift)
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
    controller: impl FnOnce(Bound<'_>, Lift<'_>) -> Result<(), Refusal>,
    mut port: impl FnMut(&EniBinding, InstanceMark, PortLift<'_>) -> Result<(), quiet_port::Refusal>,
) -> Result<(), String> {
    let Some((instance, boot)) = shown else {
        return Ok(());
    };
    let Some(standing) = lock.current_boot_mark(boot) else {
        return match ahead {
            Ahead::Untaken | Ahead::Read(Ok(false)) => Ok(()),
            Ahead::Read(Ok(true)) => Err(format!(
                "{BOOT_MARK_NAME} held this boot's id before this start took its memory, and no mark of this \
                 boot was read under the owner lock: this start ends here; the next start reads the mark \
                 again"
            )),
            Ahead::Read(Err(error)) => Err(format!(
                "{BOOT_MARK_NAME} did not read before this start took its memory ({error}), and no mark of \
                 this boot was read under the owner lock: this start ends here; the next start reads the \
                 mark again"
            )),
        };
    };
    let stands = || match lock.held_standing(pool) {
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
             this boot, and no proof of a quiet controller lifts the mark: {why}{}; {REBOOT}",
            stands()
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
    let cards =
        cards(host, lock, pool, &mappings, (instance, boot)).map_err(|why| refused(&why))?;
    let bdf = entry.bdf.as_str();
    let bound = Bound {
        host,
        bdf,
        mark: recorded,
    };
    let proof = handed(|lift| controller(bound, lift))
        .map_err(|refusal| refused(&refusal))?
        .ok_or_else(|| refused(&format_args!("the controller's proof {UNHANDED}")))?;
    let functions = mappings.eni.iter().zip(mappings.marks.eni);
    let mut ports = port_certificates(functions, &mut port).map_err(|why| refused(&why))?;
    for card in &cards.functions {
        let function = std::iter::once((&card.function, card.mark));
        let proved = port_certificates(function, &mut port).map_err(|why| {
            refused(&format_args!(
                "owner {} of the earlier process: {why}",
                card.owner
            ))
        })?;
        ports.extend(proved);
    }
    let (lifted, ahead_of) = match ports.len() {
        0 => ("the proof of a quiet controller", "the proof"),
        _ => (
            "the proofs of a quiet controller and of each recorded network function",
            "the proofs",
        ),
    };
    let took = match ahead {
        Ahead::Read(_) => format!("this start took its memory ahead of {ahead_of}"),
        Ahead::Untaken => format!("this start took no memory ahead of {ahead_of}"),
    };
    let proven = Proven::for_record(&mappings, &cards.functions, proof, ports)
        .ok_or_else(|| refused(&UNCOVERED))?;
    let several = matches!(ahead, Ahead::Untaken);
    let (gone, cleared) = lock.clear_earlier(pool, &proven);
    let mut said = String::new();
    if !gone.is_empty() {
        said = format!("; {gone} of this owner's earlier starts went back to the pool");
    }
    if let Err(error) = &cleared {
        let pool = pool.display();
        said.push_str(&format!(
            "; files of this owner's earlier starts under {pool} stay: {error}"
        ));
    }
    if said.is_empty() {
        said = format!(
            "; no file of an earlier start stood under {}, and what one left under another mount stays \
             until the host boots",
            pool.display()
        );
    }
    // The scan reads this pool alone, so files under another mount can hold pages behind a scan that found none.
    let room = match several {
        true => " where the pool has room for it",
        false => "",
    };
    #[cfg(test)]
    crate::bind::removal_step();
    lock.lift_proven_boot_mark(standing, boot, proven)
        .map_err(|error| {
            format!(
                "{BOOT_MARK_NAME} held this boot's id, and {lifted} passed, but the mark's removal failed: \
                 {error}{}; {REBOOT}",
                stands()
            )
        })?;
    Err(format!(
        "{BOOT_MARK_NAME} held this boot's id, and {lifted} lifted it: {took} and ends here{said}; the next \
         start goes on{room}"
    ))
}

#[cfg(test)]
#[path = "marked_start_tests.rs"]
pub(crate) mod tests;
