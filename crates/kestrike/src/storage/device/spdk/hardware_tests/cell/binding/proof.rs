//! The read of the stop mark ahead of an environment, the lift of a mark of this boot behind the proof that the volume's controller is quiet while it cannot write memory, and the judgment of an owner's admission over the stop marks of a state directory.
//!
//! The file stands in the head form alone: the proof and its route are the crate's `storage::device::spdk::quiet` and the admission's judgment is the crate's `bind::judged_marks`, which the start commit's crate lacks, and the start form of the binding file holds the read as the standing refusal of a mark of this boot and, in the judgment's place, the refusal of each entry at a name aside, which it does not read.
//!
//! Invariants:
//!
//! - PROOF-ALONE: the removal of a mark of this boot, [`lifted`], takes the proof's certificate by value and has one caller, the proof's last step. No word, option or environment value reaches it.
//! - UNDER-BOTH-LOCKS: The caller holds the state directory's owner lock throughout the proof. [`proved`] holds the controller's address lock through its `DeviceClaim` and releases it before the driver acquires its claim.
//! - RECORDED-FUNCTION: [`proved`] acquires the driver's `DeviceClaim` before the proof's first call; [`claimed`] acquires it before environment setup. Under the address lock, `DeviceClaim::acquire_marked` checks the live PCI pair against the record and, when present, checks the recorded instance mark. An unreadable PCI pair or a failed match leaves the function untouched.
//! - MARKED-RECORD: Under a mark from this boot, both [`proved`] and the owner's start require a recorded instance mark. Format 4 records lack that mark.
//! - MARK-KEPT: every refusal ahead of the removal leaves each entry as it stood. The refusals of a mark of this boot end with the words on the reboot: the standing refusal of such a mark, at the mark's own name and behind the path of an entry at a name aside, and each refusal of the proof ([`REBOOT`]). The pass's other refusals end in their own words: those of an entry that does not read, of bytes that are no boot's id, of a directory that does not open or does not list, and of two reads of the mark's own name that disagree. A refusal of the removal itself stands outside this rule: where the proof's last step unlinked the mark and the directory's sync behind the unlink failed, the start is refused and the mark may be gone.
//! - STANDING-READS: with no mark of this boot the read is the standing one, and the controller is not called.
//! - OWN-NAME-ALONE: [`proved`] makes the proof, and [`lifted`] removes the mark at its own name, only where both reads of the mark's own name found a mark of the running boot there: the custody check's own read, and the admission's judgment of the directory behind it, which turns that mark down. The check hands what its own read found to [`unmarked_boot`]. Where the two reads disagree, the pass is refused as a disagreement and makes no proof, in either direction: the check read a mark of the running boot and the admission then turns nothing down, as where the entry went or another took its place between the two, or the check read no such mark and the admission finds one. The admission judges that name behind every entry at a name aside, so it then turned none of those down. Beside an entry at a name aside that it turns down, a mark of the running boot among them and with or without a mark of the running boot at the mark's own name, the read is the standing one: it refuses by the line that names that entry, the controller is not called and no mark is removed.
//! - ONE-JUDGMENT: [`unmarked_boot`] and [`proved`] hold no rule of their own for a name that a removal sets the stop mark aside to or for an entry at one: each asks the admission's one function, through [`judged`]. `unmarked_boot` words its answer, and `proved` reads from it whether the entry turned down is the mark at its own name.
//! - ONE-PASS: [`proved`] decides from one pass of the custody check, `judged_mark` of `cell/measure.rs`, whose refusal carries whether the entry holds the running boot's id and where it stands. It makes the proof where that pass refuses a mark of the running boot at the mark's own name, returns `Ok` where the pass refuses nothing, and gives every other refusal on by its own line. It asks the marks no second time for what that pass answered, so a pass that failed at a read, a listing or an open refuses the start by that failure, whatever a later pass would read.
//! - LOCKED-DIRECTORY: under the owner lock the directory that [`judged`] judges is the locked one where the caller hands the path of the lock's own descriptor (`held_state`), as the probe of a command of no launch, the release and the tenure do; a caller that hands another spelling of its state directory, as a launch's probe hands its base's, judges the directory at that spelling. A directory that does not open fails the check at either spelling, a path that names no entry among them: the path of a lock's descriptor names the locked directory only on a thread that holds that descriptor at that number, so where it stops resolving the lock still holds a directory that was not read, and a directory that was not read shows no name free of a mark.

use std::io;
use std::path::Path;
use std::time::Duration;

use super::super::super::super::IdentityPart;
use super::super::super::super::disk::{DeviceClaim, SpdkAttachError};
use super::super::super::super::quiet::{Certificate, Controller, OnHost, admitted};
use super::super::measure::{
    BOOT_BYTES, Place, Refusal, UNPROVEN, UNSTOPPED, hugepages_pooled, judged_mark,
};
use super::super::owner::Refused;
use super::{Host, Recorded, SysfsKernel, bind};

/// The words that each refusal of the proof ends with, as the standing refusal of a mark of this boot does ([`UNPROVEN`]).
const REBOOT: &str = "reboot the host before the next bind";

const UNMARKED: &str = "the mapped device entry carries no mark of the instance its bind bound";

/// The refusal, behind the mark's own name, of a pass whose two reads of that name disagree in that the check's own read found a mark of the running boot there and the admission's read of the name, made behind it, turned nothing down.
const WENT: &str = "this check read a mark of this boot at the name, and the admission's read of the name behind it turned nothing down: the two reads disagree, so the pass judged no one state of the entry and entitles to no proof of a quiet controller";

/// The refusal, behind the mark's own name, of a pass whose two reads of that name disagree in that the check's own read found no mark of the running boot there and the admission's read of the name, made behind it, found one.
const CAME: &str = "this check read no mark of this boot at the name, and the admission's read of the name behind it found one: the two reads disagree, so the pass judged no one state of the entry and entitles to no proof of a quiet controller";

/// `judged` asks an owner's admission for its judgment of the stop marks of the directory at `state` in the boot `boot`, and changes no entry: [`bind::judged_marks`], the function behind `OwnerLock::unmarked_boot`, lists the directory for each name that a removal sets the mark aside to, judges each entry there and then the entry at the mark's own name by the admission's one rule, and holds each entry it judges to the directory's mount. It takes no lock. A caller under the owner lock hands the path of the lock's descriptor, so the judged directory is the locked one (LOCKED-DIRECTORY). A directory that does not open is a failure, and a path that names no entry is one: `judged` holds no exception for an absent directory. One caller of the custody check may be handed a path that names no directory, `unmarked` of `cell/counted.rs`, which reads by the run's configured path ahead of the step that makes the state directory, and it looks that path up itself.
///
/// # Errors
///
/// The outer error is that of a directory that does not open. The inner one is the admission's refusal: inside `Aside` for an entry at a name aside, and bare for the entry at the mark's own name, which the admission judges last.
fn judged(state: &Path, boot: &str) -> io::Result<Result<(), bind::BootMarkRefusal>> {
    let directory = bind::HeldDirectory::open(state)?;
    Ok(bind::judged_marks(&directory, Some(boot)).map(drop))
}

/// `unmarked_boot` is the admission's judgment of the stop marks of the directory at `state` in the boot `boot` ([`judged`]), in the custody check's words. `own` says whether the check's own read of the mark's own name, made ahead of this call, found a mark of the running boot there.
///
/// # Errors
///
/// The refusal, which says whether the entry that the admission turned down holds the running boot's id and whether it stands at a name aside, and its line. A stale mark is not turned down, at either kind of name. For an entry at a name aside the line names the entry's path: [`UNPROVEN`] behind the path for a mark of the running boot, and the admission's own words for every other entry. That path is the name as the admission's listing gave it, behind the path that `state` resolved to ahead of the admission's open and listing, or behind `state` as given where it did not resolve. The resolution is a walk of its own, apart from the open that the listing reads through, so the line names the directory that `state` led to ahead of the listing, and the listed directory is another one where the path changed between the two. For the entry at the mark's own name the line is [`UNPROVEN`] for a mark of the running boot that both reads found, and the admission's own words for every other entry that it turns down. A directory that does not open or does not list is refused as no mark of the running boot, in words that open with the mark's own name. So is a pass whose two reads of the mark's own name disagree: by [`WENT`] where `own` is set and the admission turned nothing down, and by [`CAME`] where `own` is clear and the admission turns down a mark of the running boot at that name. The one refusal that reads a mark of the running boot at the mark's own name is therefore one that both reads gave, and it alone entitles to the proof ([`Refusal::own_mark`]).
pub(crate) fn unmarked_boot(state: &Path, boot: &str, own: bool) -> Result<(), Refusal> {
    let refused = |current: bool, place: Place, line: String| Refusal {
        current,
        place,
        line,
    };
    let held = std::fs::canonicalize(state).unwrap_or_else(|_| state.to_owned());
    let disagreed = |words: &str| refused(false, Place::Own, format!("{UNSTOPPED}: {words}"));
    let refusal = match judged(state, boot) {
        Ok(Ok(())) if own => return Err(disagreed(WENT)),
        Ok(Ok(())) => return Ok(()),
        Ok(Err(refusal)) => refusal,
        Err(error) => {
            let line = format!("{UNSTOPPED}: the state directory: {error}");
            return Err(refused(false, Place::Own, line));
        }
    };
    Err(match refusal {
        bind::BootMarkRefusal::Aside(name, refusal) => {
            let entry = held.join(name);
            match *refusal {
                bind::BootMarkRefusal::Current => {
                    let line = format!("{}: {UNPROVEN}", entry.display());
                    refused(true, Place::Aside, line)
                }
                refusal => {
                    let aside = bind::BootMarkRefusal::Aside(entry.into(), Box::new(refusal));
                    refused(false, Place::Aside, aside.to_string())
                }
            }
        }
        bind::BootMarkRefusal::Current if own => refused(true, Place::Own, UNPROVEN.to_owned()),
        bind::BootMarkRefusal::Current => disagreed(CAME),
        refusal => refused(false, Place::Own, refusal.to_string()),
    })
}

/// `quiet` is the read of the stop mark ahead of an environment, made under the owner lock of `state` by a start that has admitted `nvme`: [`proved`] over the recorded controller as the host's kernel shows it, with the proof's pauses slept.
pub(crate) fn quiet(host: &Host, nvme: &Recorded, state: &Path, boot: &str) -> Result<(), String> {
    let controller = OnHost {
        host: &host.0,
        kernel: &SysfsKernel,
        bdf: nvme.bdf(),
    };
    let recorded = (&nvme.0, nvme.1.marks.nvme);
    proved(host, &controller, recorded, std::thread::sleep, state, boot)
}

/// The returned `DeviceClaim` holds the controller's address lock until the claim drops.
pub(crate) fn claimed(host: &Host, nvme: &Recorded) -> Result<DeviceClaim, Refused> {
    let claim = DeviceClaim::acquire_marked(&host.0, &nvme.0, nvme.1.marks.nvme);
    claim.map_err(|error| Refused::new(unclaimed(&error, nvme.0.pci)))
}

fn unclaimed(error: &SpdkAttachError, recorded: (u16, u16)) -> String {
    let pair = |(vendor, device): (u16, u16)| format!("{vendor:04x}:{device:04x}");
    match error {
        SpdkAttachError::DeviceLock(kind) => {
            format!("the lock of the controller's address: {kind:?}")
        }
        SpdkAttachError::Identity(IdentityPart::Pci { read }) => {
            let read = read.map_or("cannot be read".to_owned(), |live| {
                format!("reads {}", pair(live))
            });
            let held = pair(recorded);
            format!(
                "the function at the recorded address: its PCI pair {read}, and the record holds {held}"
            )
        }
        SpdkAttachError::Identity(IdentityPart::Instance) => {
            "the function at the recorded address: the host shows another instance than the one the record's bind bound".to_owned()
        }
        other => format!("the claim of the controller's address: {other:?}"),
    }
}

/// The caller holds the owner lock of `state` and calls `proved` before starting an environment. `proved` makes one pass of the custody check, `judged_mark` of `cell/measure.rs`, and decides from that pass alone (ONE-PASS). Where the pass refuses a mark of the running boot at the mark's own name, which it judges behind every entry at a name aside (OWN-NAME-ALONE), `proved` requires `nvme`'s instance mark, and the `DeviceClaim` holds the controller's address lock through the hugepage check and the quiet-controller proof. [`lifted`] removes the mark at its own name as the proof's final step, where two reads of the entry through one descriptor hold the boot's id. Where the pass refuses nothing, `proved` returns `Ok`. Every other refusal of the pass, a current-boot mark at a name aside and a read, a listing or an open that failed among them, is returned as it stands, with no call of the controller.
///
/// # Errors
///
/// `proved` returns the pass's own line for a malformed mark, for an entry at a name aside that the admission turns down, which that line names by its path, for a directory or an entry that the pass could not read, and for two reads of the mark's own name that disagree. For a current-boot mark at the mark's own name alone, the error names the missing instance mark, failed claim, failed hugepage check, or failed proof step and ends with [`REBOOT`]. Failures before unlink leave the entry intact, including when its contents have changed. An error after unlink reports the mark-removal failure.
pub(crate) fn proved<C: Controller>(
    host: &Host,
    controller: &C,
    (nvme, mark): (&bind::NvmeBinding, Option<bind::InstanceMark>),
    pause: impl FnMut(Duration),
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    match judged_mark(state, boot) {
        Ok(_) => return Ok(()),
        Err(refusal) if !refusal.own_mark(boot) => return Err(refusal.line),
        Err(_) => {}
    }
    let refused = |why: &dyn std::fmt::Display| {
        format!(
            "a driver's stop was unproven in this boot, and no proof of a quiet controller lifts its mark: {why}: {REBOOT}"
        )
    };
    let Some(bound) = mark else {
        return Err(refused(&UNMARKED));
    };
    let claim = DeviceClaim::acquire_marked(&host.0, nvme, Some(bound));
    let _claim = claim.map_err(|error| refused(&unclaimed(&error, nvme.pci)))?;
    hugepages_pooled(host).map_err(|why| refused(&why))?;
    admitted(controller, pause, |proof| lifted(state, boot, proof))
        .map_err(|refusal| refused(&refusal))
}

/// `lifted` removes the stop mark of this boot by its bytes, behind the proof whose certificate it takes by value: the entry goes only where both reads through one descriptor hold `boot`. No word, option or environment value reaches this removal, since nothing but the proof makes a [`Certificate`].
///
/// # Errors
///
/// The removal's error, and `Other` where the entry no longer holds `boot` and so stays.
fn lifted(state: &Path, boot: &str, proof: Certificate) -> io::Result<()> {
    let holds = |held: &[u8]| held == boot.as_bytes();
    if !super::super::state::remove_read(state, UNSTOPPED, BOOT_BYTES, holds)? {
        return Err(io::Error::other(format!(
            "{UNSTOPPED} no longer holds this boot's id"
        )));
    }
    let lifted =
        format!("the proof of a quiet controller lifted {UNSTOPPED} of this boot: {proof}");
    super::super::device::noted("custody", &lifted);
    Ok(())
}
