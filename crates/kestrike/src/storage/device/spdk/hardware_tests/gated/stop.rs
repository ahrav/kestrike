//! The gated `stop`: the cell's own stop, which ends 0 behind the stated end of a cycle at
//! `activation-write`.
//!
//! Invariants:
//!
//! - CELL-FIRST: The case runs the cell's stop whole and prints nothing ahead of it. A status of that stop
//!   other than 1 is the case's status, and the case adds no line to the cell's.
//! - ONE-STATE: Behind a status of 1 the case ends 0 only where every fact of [`Facts`] holds
//!   ([`Facts::stated_end`]). It reads each fact itself, behind the cell's stop, through the state
//!   directory that stop was seen to hold and under that directory's lifecycle lock; none is taken from
//!   another, and a fact that does not read does not hold. It then prints one line, [`AT_REFUSAL_TAG`],
//!   which states the cell's status, its own and the code and the reason of the refusal the cycle ended
//!   at. In every other state it keeps the cell's 1 and prints nothing. The case reads the state the
//!   cell's stop left and not why that stop ended 1: the cell's own reasons stand on the error stream,
//!   ahead of the case's line, and the gated guide lists the causes the case so passes over.
//! - RELEASED: The device counts as released only by three readings of what a release leaves. The state
//!   directory holds no binding record: a bind writes that record ahead of its first driver write, and a
//!   release removes it only once every recorded device is back on its original driver. It holds no
//!   handoff directory, the copy of that record a release works on and clears behind itself. And the
//!   kernel's driver shows the volume's block node under the identity record's serial, the read the cell's
//!   stop makes of a device that stands under no binding. A release that did not free the device leaves the
//!   record or leaves no such node.

use std::cell::Cell;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde_json::json;

use super::super::cell::binding::{self, Binder, Host};
use super::super::cell::commands::{
    self, Var, custody_exit, lifecycle, own_euid, pinned, state_opened, told,
};
use super::super::cell::device::no_iommu_allowed;
use super::super::cell::exercise::{ending, identity_serial, last_start, opening};
use super::super::cell::inputs::{Base, Reader, placed};
use super::super::cell::measure::{clock_us, inside, tagged, unrecorded_read};
use super::super::cell::owner::Opened;
use super::super::cell::tools::{PrintedWithin, window};
use super::super::cell::units::{Live, Stopped, Systemd, Units, stop_exit};
use super::held::{RETAINED, Refusal, refusal};

/// The tag of the line a gated stop prints where it ends 0 behind a cell's stop that ended 1: the stop
/// ends at the cycle's refusal. The line's object states `cell_stop`, the cell's status, `gated_stop`, the
/// case's, and `code` and `reason` of that refusal, as the start's `REFUSED` line names them. No command of
/// the cell prints a line of this tag.
pub(crate) const AT_REFUSAL_TAG: &str = "STOP-AT-REFUSAL";

/// What the cell's stop of one invocation was seen to do, through the seams the gated command hands it:
/// the state directory it made its owner object over, and what it asked of the cycle's units.
#[derive(Default)]
pub(crate) struct Watch {
    /// The device and inode of that directory. `Err` where a note did not read or two notes differ.
    dir: Cell<Option<Result<(u64, u64), ()>>>,
    /// The count of the units' listings that answered with no unit of the cycle.
    idle: Cell<u32>,
    /// Whether a listing failed or showed a unit, or the stop asked for a unit's environment or its end.
    busy: Cell<bool>,
}

impl Watch {
    /// `note` notes `dir`, the state directory the cell's stop holds, from inside that stop.
    pub(crate) fn note(&self, dir: &Path) {
        let noted = (std::fs::metadata(dir).map_err(drop)).map(|meta| (meta.dev(), meta.ino()));
        self.dir.set(match self.dir.get() {
            None => Some(noted),
            Some(first) if first == noted => Some(first),
            Some(_) => Some(Err(())),
        });
    }

    /// Whether the stop listed the cycle's units, found none in each listing and asked nothing else of
    /// them: it ended no unit and left none running.
    fn found_no_unit(&self) -> bool {
        self.idle.get() > 0 && !self.busy.get()
    }
}

/// The units of a gated stop: each call passes to the cell's own units, and the [`Watch`] keeps what the
/// cell's stop asked and what the listings answered.
pub(crate) struct Watched<'w, U>(pub(crate) U, pub(crate) &'w Watch);

impl<U: Units> Units for Watched<'_, U> {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        let listed = self.0.active(prefix, limit_us);
        match &listed {
            Ok(live) if live.is_empty() => self.1.idle.set(self.1.idle.get() + 1),
            _ => self.1.busy.set(true),
        }
        listed
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        self.1.busy.set(true);
        self.0.stop(unit, limit_us)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.1.busy.set(true);
        self.0.launched_over(unit, state, limit_us)
    }
}

/// What a gated stop reads behind a cell's stop that ended 1. Each member is one reading, as it read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
    /// The cell's custody rule over a status of 0, read with the host's boot ID and the word that allows no
    /// IOMMU as the cell's stop reads it: 0 where the rule holds no stop at 1.
    pub(crate) custody: i32,
    /// Whether the cell's stop found no unit of the cycle ([`Watch`]): it listed them, each listing
    /// answered with none, and it asked for no unit's environment and no unit's end.
    pub(crate) idle: bool,
    /// The cell's rule of a stop's status over the directory's records, for a stop that ended no unit.
    pub(crate) ruled: Result<i32, String>,
    /// The open the newest start's open record states. `None` where no such record reads.
    pub(crate) open: Option<Opened>,
    /// Whether the newest start's end record claims a clean stop: `Some(false)` for a failed end record
    /// and beside none. `None` where the record does not read.
    pub(crate) clean: Option<bool>,
    /// The refusal the owner of the newest start recorded beside the start record that stands.
    pub(crate) refusal: Option<Refusal>,
    /// The serial of the state directory's binding record: `Ok(None)` where none stands.
    pub(crate) recorded: Result<Option<String>, String>,
    /// Whether a release's handoff directory stands. `None` where the lookup failed.
    pub(crate) handoff: Option<bool>,
    /// Whether the kernel's driver shows the volume's block node under the identity record's serial.
    pub(crate) shown: bool,
}

impl Facts {
    /// `stated_end` is the judgment: the refusal the cycle ended at, where the cell's 1 is the status of
    /// that end alone. That is where the custody rule holds no stop; the stop found no unit; the cell's own
    /// rule gives 1 for the records; the newest start's open is refused with no clean end record; that
    /// start's owner recorded [`RETAINED`]; and the device is released: no binding record and no handoff
    /// directory stand, and the kernel shows the volume. `None` in every other state.
    pub(crate) fn stated_end(&self) -> Option<&Refusal> {
        let ended =
            self.ruled == Ok(1) && self.open == Some(Opened::Refused) && self.clean == Some(false);
        let released = self.recorded == Ok(None) && self.handoff == Some(false) && self.shown;
        let retained = |(code, reason): &&Refusal| {
            (code.as_str(), reason.as_deref()) == (RETAINED.0, Some(RETAINED.1))
        };
        (self.refusal.as_ref())
            .filter(retained)
            .filter(|_| self.custody == 0 && self.idle && ended && released)
    }
}

/// `read` reads the [`Facts`] behind a cell's stop that ended 1, for the words of `var` and the owner and
/// the host of that stop's caller. It opens the state directory once, as the cell's stop opens its own,
/// and reads every record through that descriptor under the directory's lifecycle lock, which a start
/// holds from ahead of its bind through its unwind. `shown` reads the kernel's node of the serial it is
/// given, for the base whose state path is that descriptor's. It returns the facts with that lock: the
/// caller holds it through its judgment and its line, as the cell's stop prints and judges under its own,
/// so no start of the directory begins between the readings and the status they give.
///
/// `None`, which keeps the cell's status, where the words do not read, where the directory does not open
/// or is not the one `watch` saw the cell's stop hold, where another command holds the lifecycle lock,
/// and where the start history or the identity record does not read.
fn read(
    var: Var<'_>,
    (owner, host): (u32, &Host),
    watch: &Watch,
    shown: impl FnOnce(&Base, &str) -> bool,
) -> Option<(Facts, std::fs::File)> {
    let base = Reader(var).stop_base().ok()?;
    let held = state_opened(&base.state, owner).ok()?;
    let own = held.metadata().ok()?;
    if watch.dir.get() != Some(Ok((own.dev(), own.ino()))) {
        return None;
    }
    let base = Base {
        state: pinned(&held),
        ..base
    };
    let dir = base.state.as_path();
    let cycle = lifecycle(dir).ok()?;
    let last = last_start(dir).ok()?;
    let serial = identity_serial(dir, &base).ok()?;
    let boot = host.instance_and_boot().map(|(_, boot)| boot);
    let open = opening(dir, last, &base).ok().flatten();
    let end = ending(dir, last, &base).ok();
    let facts = Facts {
        custody: custody_exit(0, dir, boot.as_deref(), no_iommu_allowed()),
        idle: watch.found_no_unit(),
        ruled: stop_exit(dir, &base, false),
        open: open.map(|(open, _)| open.open),
        clean: end.map(|end| end.is_some_and(|(_, clean)| clean)),
        refusal: refusal(dir, (&base.run, base.cycle), last),
        recorded: binding::recorded_serial(dir),
        handoff: (binding::handoff_opened(&held).ok()).map(|handoff| handoff.is_some()),
        shown: shown(&base, &serial),
    };
    Some((facts, cycle))
}

/// `stop_under` is the one composition the command and its cases run: the cell's stop `cell`, which is
/// handed a [`Watch`] for its seams, and the judgment behind it. It returns the status of `cell` where
/// that is not 1, and where [`read`] gives no facts or [`Facts::stated_end`] no refusal. Behind the one
/// state it prints the [`AT_REFUSAL_TAG`] line to `out` and returns 0; a line that does not print is told
/// and keeps the cell's status. It holds the lifecycle lock of [`read`] until it returns.
pub(crate) fn stop_under(
    var: Var<'_>,
    caller: (u32, &Host),
    cell: impl FnOnce(&Watch) -> i32,
    shown: impl FnOnce(&Base, &str) -> bool,
    out: &mut impl Write,
) -> i32 {
    let watch = Watch::default();
    let exit = cell(&watch);
    if exit != 1 {
        return exit;
    }
    let Some((facts, _cycle)) = read(var, caller, &watch, shown) else {
        return exit;
    };
    let Some((code, reason)) = facts.stated_end() else {
        return exit;
    };
    let line = json!({ "cell_stop": exit, "gated_stop": 0, "code": code, "reason": reason });
    match tagged(out, AT_REFUSAL_TAG, &line.to_string()) {
        Ok(()) => 0,
        Err(error) => {
            told(format_args!("standard output: {:?}", error.kind()));
            exit
        }
    }
}

/// The gated stop's command: [`stop_under`] over the cell's stop as the cell's own command composes it,
/// with the same caller, placement, owner object and clock, and with the host's service manager behind a
/// [`Watched`]. The owner object's factory notes the directory the cell's stop holds. The kernel's node is
/// read once, as the cell's stop reads a device that stands under no binding, inside one window of the
/// command's limit. The line waits for a writable standard output no longer than that limit, and not at
/// all where the limit's word does not read, which the cell's stop has by then refused.
pub(crate) fn stop_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let caller = (0, (own_euid(), &host));
    let cell = |watch: &Watch| {
        let kind = |binder: Binder, _: Option<&str>| {
            watch.note(binder.state_dir());
            commands::ebs_stop(var, binder)
        };
        let units = |base: &Base| Watched(Systemd::new(base.limit_s), watch);
        commands::stop_as(var, &placed, caller, &kind, units, &mut clock_us)
    };
    let shown = |base: &Base, serial: &str| {
        let binder = Binder::new(host.clone(), base.state.clone());
        window(&mut clock_us, base.limit_s).is_some_and(|limit| {
            unrecorded_read(&binder, serial, &|| inside(clock_us(), limit)).is_some()
        })
    };
    let limit_s = Reader(var).limit_s().unwrap_or(0);
    let mut out = PrintedWithin {
        clock: &mut clock_us,
        limit_s,
    };
    stop_under(var, (caller.0, &host), cell, shown, &mut out)
}
