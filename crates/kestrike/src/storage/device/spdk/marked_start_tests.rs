//! - LIFTED-BY-THE-PROOF: a start under a mark of the running boot completes the proof, removes the mark at the proof's last step and ends with the lift's line before any native call. A second `DeviceLock::acquire` of the controller's address returns `WouldBlock` before `admitted` and again before `lift(proof)`. The next start passes its admission and attaches in the same boot.
//! - MARK-KEPT: a refusal before the first controller call or at an intermediate proof step preserves the mark's inode and bytes. Admission then refuses the start.
//! - LISTED-RECORD: a record that the driver's identity table refuses ends the start under the bound claim, ahead of each network function's claim and of every proof, with the mark kept. A record of each row of the table, as a bind publishes it, passes.
//! - STANDING-READS: the admission judges a mark of another boot, a malformed mark and a missing mark, and the controller's log stays empty.
//! - REMOVES-ITS-FILE: a proven lift removes the file the start read. A replacing file and changed bytes stay.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::super::attach_tests::stamp_pci;
use super::super::disk::PortClaim;
use super::super::disk_tests::{Call, calls};
use super::super::quiet::Controller;
use super::super::quiet::tests::{CALLS, DISABLED, Double, LEFT, ORDER, Scene};
use super::super::quiet_port;
use super::super::quiet_port::tests as port;
use super::super::withheld::Handed;
use super::super::withheld_tests::{MARK, Rig, record_mark, released, stamp_mark, unmarked};
use super::{
    Ahead, Bound, Proven, Quieted, marked_ahead, port_certificates, quiet_boot, under_mark,
};
use crate::bind::{
    Custody, DEVICE_LOCKS, DeviceKind, DeviceLock, EniBinding, HeldRanges, Host, InstanceMark,
    Mappings, NvmeBinding, OwnerLock, guarded,
};
use crate::native::{Unopened, registration_tests};

const NAME: &str = "cell-unstopped";
const EARLIER: &str = "f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0f";
const LIFTED: &str = "cell-unstopped held this boot's id, and the proof of a quiet controller lifted it: this start \
                      took its memory ahead of the proof and ends here; the next start goes on";

fn line(why: &str) -> String {
    format!(
        "cell-unstopped holds this boot's id: a process may have taken this state directory's device in this \
         boot, and no proof of a quiet controller lifts the mark: {why}; reboot the host before the next start"
    )
}

struct Place {
    rig: Rig,
    instance: String,
    boot: String,
    exchanged: Cell<bool>,
    carded: Cell<bool>,
}

const _: () = assert!(MARK == port::MARK);

/// A controller whose function another takes the place of at the open of its device file: where `exchange` names the host and the address, the host shows another instance mark there from that open on.
pub(crate) struct Exchanging<'a, F> {
    pub(crate) function: &'a F,
    pub(crate) exchange: Option<(&'a Host, &'a str)>,
}

impl<F: Controller> Controller for Exchanging<'_, F> {
    type Config = F::Config;
    type Registers = F::Registers;

    fn config(&self) -> io::Result<F::Config> {
        self.function.config()
    }

    fn registers(&self) -> Result<F::Registers, Unopened> {
        if let Some((host, bdf)) = self.exchange {
            stamp_mark(host, bdf, MARK + 1);
        }
        self.function.registers()
    }
}

impl Place {
    fn new(bdf: &str) -> Self {
        let rig = unmarked(bdf);
        let mappings = rig.setup.lock.mappings().unwrap();
        Self {
            rig,
            instance: mappings.instance,
            boot: mappings.boot,
            exchanged: Cell::new(false),
            carded: Cell::new(false),
        }
    }

    fn mark(&self) -> PathBuf {
        self.rig.setup.state.join(NAME)
    }

    fn pool(&self) -> PathBuf {
        let pool = self.rig.setup.state.with_extension("pool");
        fs::create_dir_all(&pool).unwrap();
        fs::set_permissions(&pool, fs::Permissions::from_mode(0o700)).unwrap();
        pool
    }

    /// Creates the directory a killed start leaves in the hugepage pool.
    fn held(&self, files: usize, len: u64) -> PathBuf {
        let held = self.rig.setup.lock.held_memory(&self.pool()).unwrap();
        for name in ["arena", "library-0", "library-1"].iter().take(files) {
            held.mapped(name, len, |_| Ok(())).unwrap();
        }
        held.killed()
    }

    fn laid(&self, ranges: u32) -> HeldRanges {
        let ranges = std::num::NonZeroU32::new(ranges).unwrap();
        for owner in 0..ranges.get() {
            self.card(owner);
        }
        let laid = self.rig.setup.lock.held_ranges(&self.pool(), ranges);
        let laid = laid.unwrap();
        for k in 0..ranges.get() {
            let range = laid.range(k).unwrap().directory().unwrap();
            range.mapped("arena", 4096, |_| Ok(())).unwrap();
        }
        laid
    }

    /// Writes the record of owner `owner`'s state directory: the network function at [`ENI`] alone.
    fn card(&self, owner: u32) -> PathBuf {
        let state = self.rig.setup.state.join(format!("owner.{owner}"));
        self.carded.set(true);
        if state.exists() {
            return state;
        }
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let mut record = self.rig.setup.lock.mappings().unwrap();
        (record.nvme, record.marks.nvme) = (None, None);
        record.eni = Some(crate::bind::mappings_tests::eni(1));
        record.marks.eni = Self::bound();
        record.write(&state.join("mappings")).unwrap();
        drop(OwnerLock::acquire(&state).unwrap());
        stamp_mark(self.rig.setup.host(), ENI, MARK);
        state
    }

    fn held_by_range(&self, ranges: u32) -> PathBuf {
        self.laid(ranges).killed()
    }

    /// Plants the mark a killed owner leaves: the running boot's id.
    fn killed(&self) {
        fs::write(self.mark(), &self.boot).unwrap();
    }

    /// The inode detects replacement even when the bytes match; the bytes detect edits to the same inode.
    fn standing(&self) -> Option<(u64, Vec<u8>)> {
        let inode = fs::metadata(self.mark()).ok()?.ino();
        Some((inode, fs::read(self.mark()).unwrap()))
    }

    fn shown(&self) -> Option<(&str, &str)> {
        Some((&self.instance, &self.boot))
    }

    fn bound() -> Option<InstanceMark> {
        Some(InstanceMark::of(MARK))
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Read {
    /// The line of a start that ended marked: the proof's refusal, the lift's line, or the admission's.
    marked: Option<String>,
    /// The count of native calls when the proof removed the mark.
    native_at_lift: Option<usize>,
    /// Each entry records whether a second `DeviceLock::acquire` for `entry.bdf` returned `WouldBlock`: first before `admitted`, then before `lift(proof)` if the proof reaches it.
    address_locked: Vec<bool>,
}

fn read(
    place: &Place,
    double: &Double,
    shown: Option<(&str, &str)>,
    mark: Option<InstanceMark>,
) -> Read {
    read_behind(place, double, shown, mark, &Ahead::Read(Ok(false)))
}

fn second_refused(place: &Place, bdf: &str) -> bool {
    let locks = (place.rig.setup.host()).under_root(Path::new(DEVICE_LOCKS));
    let second = DeviceLock::acquire(&locks, bdf).map(drop);
    second.map_err(|error| error.kind()) == Err(io::ErrorKind::WouldBlock)
}

struct Wired<'d> {
    double: &'d port::Double,
    locked: RefCell<Vec<bool>>,
}

impl<'d> Wired<'d> {
    fn over(double: &'d port::Double) -> Self {
        let locked = RefCell::default();
        Self { double, locked }
    }

    fn proved(
        &self,
        place: &Place,
        function: &EniBinding,
        mark: InstanceMark,
        lift: super::PortLift<'_>,
    ) -> Result<(), quiet_port::Refusal> {
        let held = || {
            let refused = second_refused(place, &function.eni.bdf);
            self.locked.borrow_mut().push(refused);
        };
        held();
        let pause = |interval| self.double.paused(interval);
        quiet_port::admitted(self.double, mark, pause, |proof| {
            held();
            lift(proof)
        })
    }
}

fn stated(place: &Place, mark: Option<InstanceMark>) {
    let path = place.rig.setup.state.join("mappings");
    let Ok(mut record) = Mappings::read(&path) else {
        return;
    };
    record.marks.nvme = record.nvme.as_ref().and(mark);
    record.marks.eni = record.eni.as_ref().and(mark);
    record.write(&path).unwrap();
}

fn read_behind(
    place: &Place,
    double: &Double,
    shown: Option<(&str, &str)>,
    mark: Option<InstanceMark>,
    ahead: &Ahead,
) -> Read {
    stated(place, mark);
    read_wired(place, double, None, shown, ahead)
}

fn read_wired(
    place: &Place,
    double: &Double,
    wired: Option<&Wired<'_>>,
    shown: Option<(&str, &str)>,
    ahead: &Ahead,
) -> Read {
    let (lock, host) = (&place.rig.setup.lock, place.rig.setup.host());
    let at_lift = Cell::new(None);
    let address_locked = RefCell::new(Vec::new());
    let controller = |bound: super::Bound<'_>, lift: super::Lift<'_>| {
        let at = Cell::new("");
        let function = bound.on(|bdf| {
            at.set(bdf);
            let exchange = place.exchanged.get().then_some((host, bdf));
            Exchanging {
                function: double,
                exchange,
            }
        });
        let second_holder = || {
            let refused = second_refused(place, at.get());
            address_locked.borrow_mut().push(refused);
        };
        second_holder();
        let pause = |interval| double.paused(interval);
        function.admitted(pause, |proof| {
            at_lift.set(Some(calls().len()));
            second_holder();
            lift(proof)
        })
    };
    let spare = port::Double::over(port::Scene::killed());
    let port = |function: &EniBinding, mark: InstanceMark, lift: super::PortLift<'_>| match wired {
        Some(wired) => wired.proved(place, function, mark, lift),
        None => {
            assert!(
                place.carded.get(),
                "a case that records a network function gives its double"
            );
            quiet_port::admitted(&spare, mark, |interval| spare.paused(interval), lift)
        }
    };
    let proved = under_mark(host, lock, shown, ahead, &place.pool(), controller, port);
    let boot = shown.map(|(_, boot)| boot);
    let admission =
        proved.and_then(|()| lock.admit_boot(boot).map_err(|refused| refused.to_string()));
    Read {
        marked: admission.err(),
        native_at_lift: at_lift.get(),
        address_locked: address_locked.into_inner(),
    }
}

const ADMITTED: Read = Read {
    marked: None,
    native_at_lift: None,
    address_locked: Vec::new(),
};

#[test]
fn a_start_under_a_mark_of_the_running_boot_lifts_it_behind_the_proof_and_ends_and_the_next_start_attaches()
 {
    let place = Place::new("0000:c9:01.0");
    let lock = &place.rig.setup.lock;
    place.killed();
    let double = Double::over(Scene::killed());

    let first = read(&place, &double, place.shown(), Place::bound());
    let lifted = Read {
        marked: Some(lifted_bare(LIFTED, &place)),
        native_at_lift: Some(0),
        address_locked: vec![true, true],
    };
    assert_eq!(
        first, lifted,
        "the start that lifted the mark ends there, with no native call made"
    );
    assert_eq!(
        double.log(),
        ORDER[..CALLS],
        "the proof's calls, in its order"
    );
    assert_eq!(double.writes(), [DISABLED], "one write: the disable");
    assert_eq!(
        place.standing(),
        None,
        "the proof's last step removed the mark"
    );

    let again = Double::over(Scene::killed());
    let second = read(&place, &again, place.shown(), Place::bound());
    assert_eq!(second, ADMITTED, "the next start meets no mark");
    assert_eq!(again.log(), [""; 0], "and calls no controller");
    let laid = lock.lay_boot_mark(&place.boot).unwrap();
    let mut registration = registration_tests::registered(&place.rig.env, &place.rig.arena);
    let pending = place.rig.checked(&mut registration);
    assert!(calls().contains(&Call::Connect), "the next start attached");
    released(Handed::Pending(pending), registration);
    lock.lift_boot_mark(laid).unwrap();
    assert_eq!(place.standing(), None);
}

#[derive(Debug, PartialEq, Eq)]
struct Refused {
    line: String,
    controller_calls: usize,
    native_calls: usize,
    mark_kept: bool,
}

fn refused(
    place: &Place,
    scene: Scene,
    shown: Option<(&str, &str)>,
    mark: Option<InstanceMark>,
) -> (Refused, Vec<u32>) {
    let planted = place.standing();
    let double = Double::over(scene);
    let left = read(place, &double, shown, mark);
    assert_eq!(left.native_at_lift, None, "a refused start removes no mark");
    let refused = Refused {
        line: left.marked.expect("the start ends marked"),
        controller_calls: double.log().len(),
        native_calls: calls().len(),
        mark_kept: planted.is_some() && place.standing() == planted,
    };
    (refused, double.writes())
}

fn kept(why: &str, controller_calls: usize) -> Refused {
    Refused {
        line: line(why),
        controller_calls,
        native_calls: 0,
        mark_kept: true,
    }
}

#[test]
fn a_refusal_ahead_of_the_proof_calls_no_controller_and_keeps_the_mark() {
    let unmarked = Place::new("0000:c9:02.0");
    unmarked.killed();
    let why = "the mapped device entry carries no mark of the instance its bind bound";
    assert_eq!(
        refused(&unmarked, Scene::killed(), unmarked.shown(), None).0,
        kept(why, 0),
        "an entry with no instance mark"
    );

    let other = Place::new("0000:c9:03.0");
    other.killed();
    stamp_mark(other.rig.setup.host(), "0000:c9:03.0", MARK + 1);
    assert_eq!(
        refused(&other, Scene::killed(), other.shown(), Place::bound()).0,
        kept("the bound claim: Identity(Instance)", 0),
        "a function of another instance at the recorded address"
    );

    let model = Place::new("0000:c9:04.0");
    model.killed();
    let device = model.rig.setup.host().pci("0000:c9:04.0").join("device");
    fs::write(device, "0x8062\n").unwrap();
    let why = "the bound claim: Identity(Pci { read: Some((7439, 32866)) })";
    assert_eq!(
        refused(&model, Scene::killed(), model.shown(), Place::bound()).0,
        kept(why, 0),
        "a function of another PCI pair at the recorded address"
    );

    let held = Place::new("0000:c9:05.0");
    held.killed();
    let locks = held.rig.setup.host().under_root(Path::new(DEVICE_LOCKS));
    let address = DeviceLock::acquire(&locks, "0000:c9:05.0").unwrap();
    assert_eq!(
        refused(&held, Scene::killed(), held.shown(), Place::bound()).0,
        kept("the bound claim: DeviceLock(WouldBlock)", 0),
        "another holder of the address lock"
    );
    drop(address);

    let moved = Place::new("0000:c9:06.0");
    fs::write(moved.mark(), EARLIER).unwrap();
    let shown = Some((moved.instance.as_str(), EARLIER));
    let why = "the mappings are not this host's from this boot: Boot";
    assert_eq!(
        refused(&moved, Scene::killed(), shown, Place::bound()).0,
        kept(why, 0),
        "mappings of another boot than the running one"
    );
}

#[test]
fn a_proof_under_the_mark_of_a_format_5_record_refuses_another_function_and_lifts_for_the_bound_one()
 {
    let other = Place::new("0000:ca:10.0");
    other.killed();
    record_mark(&other.rig.setup.state, MARK + 1);
    let recorded = other.rig.setup.lock.mappings().unwrap().marks.nvme;
    assert_eq!(recorded, Some(InstanceMark::of(MARK + 1)));
    assert_eq!(
        refused(&other, Scene::killed(), other.shown(), recorded),
        (kept("the bound claim: Identity(Instance)", 0), vec![])
    );

    let bound = Place::new("0000:ca:11.0");
    bound.killed();
    record_mark(&bound.rig.setup.state, MARK);
    let recorded = bound.rig.setup.lock.mappings().unwrap().marks.nvme;
    let double = Double::over(Scene::killed());
    let lifted = read(&bound, &double, bound.shown(), recorded);
    assert_eq!(lifted.marked, Some(lifted_bare(LIFTED, &bound)));
    assert_eq!(lifted.native_at_lift, Some(0));
    assert_eq!(bound.standing(), None);
}

/// Writes `change` into the volume's entry of `place`'s record and shows the entry's PCI pair for the function at its address, so the bound claim of the changed entry passes.
fn recorded_as(place: &Place, change: impl FnOnce(&mut NvmeBinding)) {
    let path = place.rig.setup.state.join("mappings");
    let mut record = Mappings::read(&path).unwrap();
    let entry = record.nvme.as_mut().unwrap();
    change(entry);
    stamp_pci(place.rig.setup.host(), &entry.bdf, entry.pci);
    record.write(&path).unwrap();
}

/// What a start under a killed owner's mark left of a place: its line, the count of the controller's calls, the controller's writes, the count of a network function's calls, the count of native calls, and whether the mark's file stands as it was planted.
type Ended = (Option<String>, usize, Vec<u32>, usize, usize, bool);

/// A start over `place`, whose record states the bound mark for each function it names, with a controller and a network function that a killed owner left.
fn ended(place: &Place) -> Ended {
    stated(place, Place::bound());
    let planted = place.standing();
    let double = Double::over(Scene::killed());
    let device = port::Double::over(port::Scene::killed());
    let (wired, clear) = (Wired::over(&device), Ahead::Read(Ok(false)));
    let left = read_wired(place, &double, Some(&wired), place.shown(), &clear);
    let kept = planted.is_some() && place.standing() == planted;
    let calls = (double.log().len(), device.log().len(), calls().len());
    (
        left.marked,
        calls.0,
        double.writes(),
        calls.1,
        calls.2,
        kept,
    )
}

/// The end of a start that `why` refused ahead of every call: the start's line around `why`, no call of the controller or of a network function, nothing written, no native call, and the mark's file as it stood.
fn unproved(why: &str) -> Ended {
    (Some(line(why)), 0, vec![], 0, 0, true)
}

/// The refusal of a record whose kind and PCI pair the driver's identity table does not list: the pair stands in the table in a row of kind `nvme` alone.
const NO_ROW: &str = "the mapped device entry: the driver's identity table holds no row for its kind and its PCI pair 1d0f:cd01";

/// LISTED-RECORD, for a record of kind `ebs` whose PCI pair has no row of that kind, over a function that shows that pair and the recorded instance, so the bound claim passes. The start ends by the line that names the pair, with no call of the controller or of a network function, nothing written, no native call and the mark's file as it stood. The refusal stands ahead of each claim of a network function: beside a recorded network function whose lock another holds, and beside two owners below the root that record a function whose lock another holds, the line is the record's.
#[test]
fn a_record_with_no_row_of_the_identity_table_ends_the_owner_s_start_ahead_of_each_port_s_claim_and_each_proof()
 {
    let unlisted = |entry: &mut NvmeBinding| entry.pci = (0x1d0f, 0xcd01);
    let alone = Place::new("0000:cb:10.0");
    alone.killed();
    recorded_as(&alone, unlisted);
    let alone = ended(&alone);

    let carded = Place::new("0000:cb:12.0");
    carded.killed();
    wired(&carded);
    recorded_as(&carded, unlisted);
    let locks = carded.rig.setup.host().under_root(Path::new(DEVICE_LOCKS));
    let port = DeviceLock::acquire(&locks, ENI).unwrap();
    let carded = ended(&carded);
    drop(port);

    let several = Place::new("0000:cb:13.0");
    several.killed();
    for owner in 0..2 {
        several.card(owner);
    }
    recorded_as(&several, unlisted);
    let locks = several.rig.setup.host().under_root(Path::new(DEVICE_LOCKS));
    let card = DeviceLock::acquire(&locks, ENI).unwrap();
    let several = ended(&several);
    drop(card);

    assert_eq!(
        [alone, carded, several],
        [unproved(NO_ROW), unproved(NO_ROW), unproved(NO_ROW)],
        "the record alone, beside a recorded network function, and beside two owners below the root"
    );
}

/// LISTED-RECORD, for the row's serial rule: an EBS record whose serial is the id of another volume than its own, over a function that shows the recorded pair and instance, ends the start by the rule's line, with no call of the controller or of a network function, nothing written, no native call and the mark's file as it stood.
#[test]
fn an_ebs_record_whose_serial_is_another_volume_s_ends_the_owner_s_start_with_no_call_and_the_mark_kept()
 {
    let place = Place::new("0000:cb:11.0");
    place.killed();
    recorded_as(&place, |entry| {
        entry.serial = "vol0fedcba9876543210".to_owned();
    });
    let rule = "the mapped device entry: its serial breaks the rule of its row of the driver's identity table";
    assert_eq!(ended(&place), unproved(rule));
}

/// LISTED-RECORD, its admitting side: a record of each row of the driver's identity table, as a bind of the row's kind publishes it, passes the check, and the proof runs its whole order over the recorded function and lifts the mark. The four records are written out here, a volume-ID row's serial as the `vol` form of the record's volume and a stated row's as an operator states one, and their kinds and pairs are held to the table's rows, so a row that the table gains fails the case until its record stands here.
#[test]
fn a_record_that_a_bind_publishes_passes_the_identity_table_s_check_for_each_row_of_the_table() {
    let published = [
        (
            "0000:cb:14.0",
            DeviceKind::Ebs,
            0x8061,
            "vol0123456789abcdef0",
        ),
        (
            "0000:cb:15.0",
            DeviceKind::Nvme,
            0xcd01,
            "AWS1F2E3D4C5B6A79801",
        ),
        (
            "0000:cb:16.0",
            DeviceKind::Hdd,
            0x8061,
            "vol0123456789abcdef0",
        ),
        (
            "0000:cb:17.0",
            DeviceKind::Hdd,
            0xcd02,
            "AWS1F2E3D4C5B6A79802",
        ),
    ];
    let mut rows: Vec<_> = crate::bind::identities()
        .map(|(kind, _, pci)| (kind.name(), pci))
        .collect();
    let mut held: Vec<_> = published
        .iter()
        .map(|(_, kind, device, _)| (kind.name(), (0x1d0f, *device)))
        .collect();
    rows.sort_unstable();
    held.sort_unstable();
    assert_eq!(held, rows, "one record for each row of the identity table");
    for (bdf, kind, device, serial) in published {
        let place = Place::new(bdf);
        place.killed();
        recorded_as(&place, |entry| {
            (entry.kind, entry.pci) = (kind, (0x1d0f, device));
            entry.serial = serial.to_owned();
        });
        let double = Double::over(Scene::killed());
        let lifted = read(&place, &double, place.shown(), Place::bound());
        let row = format!("{} 1d0f:{device:04x}", kind.name());
        assert_eq!(lifted.marked, Some(lifted_bare(LIFTED, &place)), "{row}");
        assert_eq!(double.log(), ORDER[..CALLS], "{row}: the proof's calls");
        assert_eq!(place.standing(), None, "{row}: the mark is lifted");
    }
}

#[test]
fn a_proof_that_ends_at_a_middle_step_keeps_the_mark() {
    let busy = Place::new("0000:c9:07.0");
    busy.killed();
    let mut scene = Scene::killed();
    scene.unopened = Some(|| Unopened::Busy);
    let why = "step 3 (the function's device file): the group has another holder";
    assert_eq!(
        refused(&busy, scene, busy.shown(), Place::bound()),
        (kept(why, 3), vec![]),
        "a device file that does not open"
    );

    let mastering = Place::new("0000:c9:08.0");
    mastering.killed();
    let mut scene = Scene::killed();
    scene.behind_open = LEFT;
    let why = "step 4 (the command register): bus mastering reads set";
    assert_eq!(
        refused(&mastering, scene, mastering.shown(), Place::bound()),
        (kept(why, 4), vec![]),
        "bus mastering still set behind the open"
    );

    let ready = Place::new("0000:c9:09.0");
    ready.killed();
    let mut scene = Scene::killed();
    scene.drops_ready = None;
    let why =
        "step 6 (the controller's disable): ready stayed set through 1000 reads of the status";
    assert_eq!(
        refused(&ready, scene, ready.shown(), Place::bound()),
        (kept(why, 1008), vec![DISABLED]),
        "a controller that keeps ready set behind the disable's write"
    );
}

#[test]
fn a_mark_of_another_standing_reaches_the_admission_with_the_controller_uncalled() {
    let place = Place::new("0000:c9:0a.0");
    let double = Double::over(Scene::killed());
    let judged = |shown, mark| {
        let left = read(&place, &double, shown, mark);
        (
            left,
            double.log().len(),
            place.standing().map(|(_, bytes)| bytes),
        )
    };
    let marked = |line: &str| Read {
        marked: Some(line.to_owned()),
        native_at_lift: None,
        address_locked: Vec::new(),
    };

    assert_eq!(
        judged(place.shown(), Place::bound()),
        (ADMITTED, 0, None),
        "no mark"
    );

    fs::write(place.mark(), EARLIER).unwrap();
    assert_eq!(
        judged(place.shown(), Place::bound()),
        (ADMITTED, 0, None),
        "the admission removes a mark of another boot"
    );

    fs::write(place.mark(), "no boot's id").unwrap();
    let malformed = "cell-unstopped holds no boot's id; reboot the host before the next start and remove the file";
    assert_eq!(
        judged(place.shown(), Place::bound()),
        (marked(malformed), 0, Some(b"no boot's id".to_vec())),
        "a malformed mark"
    );
    let equal = Some((place.instance.as_str(), "no boot's id"));
    let current = "cell-unstopped holds this boot's id: a process may have taken this state directory's device in \
                   this boot, and no stop of it was proven; reboot the host before the next start";
    assert_eq!(
        judged(equal, Place::bound()),
        (marked(current), 0, Some(b"no boot's id".to_vec())),
        "a mark that equals a malformed boot id"
    );

    place.killed();
    let unread = "cell-unstopped stands and the host's boot id cannot be read; reboot the host before the next start";
    assert_eq!(
        judged(None, Place::bound()),
        (marked(unread), 0, Some(place.boot.clone().into_bytes())),
        "a host whose instance and boot do not read"
    );
}

#[test]
fn the_host_s_own_route_refuses_a_function_whose_config_does_not_open_and_keeps_the_mark() {
    let place = Place::new("0000:c9:0b.0");
    place.killed();
    let planted = place.standing();
    let (lock, host) = (&place.rig.setup.lock, place.rig.setup.host());
    let clear = Ahead::Read(Ok(false));
    stated(&place, Place::bound());
    let refused = quiet_boot(host, lock, place.shown(), &clear, &place.pool()).unwrap_err();
    let step = line("step 1 (the function's open by its config): ");
    let (opening, _) = step.split_once("; reboot").unwrap();
    assert!(refused.starts_with(opening), "{refused}");
    assert!(
        refused.ends_with("; reboot the host before the next start"),
        "{refused}"
    );
    assert_eq!(place.standing(), planted);
    assert_eq!(calls(), [], "the route makes no native call");
}

fn certificate(place: &Place, mark: u64) -> Quieted {
    let (double, host) = (Double::over(Scene::killed()), place.rig.setup.host());
    let entry = place.rig.setup.lock.mappings().unwrap().nvme.unwrap();
    stamp_mark(host, &entry.bdf, mark);
    let bound = Bound::to(host, &entry.bdf, InstanceMark::of(mark));
    let function = bound.on(|_| Exchanging {
        function: &double,
        exchange: None,
    });
    let mut made = None;
    let kept = |proof| {
        made = Some(proof);
        Ok(())
    };
    let pause = |interval| double.paused(interval);
    function.admitted(pause, kept).unwrap();
    made.unwrap()
}

fn port_certificate() -> quiet_port::Certificate {
    let double = port::Double::over(port::Scene::killed());
    let mut made = None;
    let kept = |proof| {
        made = Some(proof);
        Ok(())
    };
    let pause = |interval| double.paused(interval);
    quiet_port::admitted(&double, InstanceMark::of(MARK), pause, kept).unwrap();
    made.unwrap()
}

fn proven(place: &Place) -> Proven {
    let mut record = place.rig.setup.lock.mappings().unwrap();
    record.marks.nvme = Place::bound();
    Proven::for_record(&record, &[], certificate(place, MARK), Vec::new()).unwrap()
}

#[test]
fn a_proven_lift_removes_the_file_the_start_read_and_no_other() {
    let place = Place::new("0000:c9:0c.0");
    let lock = &place.rig.setup.lock;
    let boot = place.boot.as_str();

    place.killed();
    let read = lock.current_boot_mark(boot).unwrap();
    lock.lift_proven_boot_mark(read, boot, proven(&place))
        .unwrap();
    assert_eq!(place.standing(), None, "the mark the start read is removed");

    place.killed();
    let read = lock.current_boot_mark(boot).unwrap();
    fs::remove_file(place.mark()).unwrap();
    place.killed();
    let replaced = place.standing();
    let displaced = lock
        .lift_proven_boot_mark(read, boot, proven(&place))
        .unwrap_err();
    assert_eq!(
        displaced.to_string(),
        "cell-unstopped: its name links another file than the one this process laid or read, which stays as \
         it stands"
    );
    assert_eq!(
        place.standing(),
        replaced,
        "a file that replaced the mark stays"
    );

    let read = lock.current_boot_mark(boot).unwrap();
    fs::write(place.mark(), EARLIER).unwrap();
    let changed = place.standing();
    let reread = lock
        .lift_proven_boot_mark(read, boot, proven(&place))
        .unwrap_err();
    assert_eq!(
        reread.to_string(),
        "cell-unstopped: second read: the mark holds the running boot's id no longer"
    );
    assert_eq!(
        place.standing(),
        changed,
        "bytes that changed in place stay"
    );
}

#[test]
fn only_a_mark_that_holds_a_well_formed_running_boot_s_id_reads_as_current() {
    let place = Place::new("0000:c9:0d.0");
    let lock = &place.rig.setup.lock;
    let current = |held: Option<&str>, boot: &str| {
        let _ = fs::remove_file(place.mark());
        if let Some(held) = held {
            fs::write(place.mark(), held).unwrap();
        }
        lock.current_boot_mark(boot).is_some()
    };
    let boot = place.boot.as_str();
    assert!(current(Some(boot), boot), "the running boot's id");
    assert!(!current(None, boot), "no mark");
    assert!(!current(Some(EARLIER), boot), "another boot's id");
    assert!(!current(Some("no boot's id"), boot), "a malformed mark");
    assert!(
        !current(Some("no boot's id"), "no boot's id"),
        "a malformed boot id"
    );
    let longer = format!("{boot}\n");
    assert!(
        !current(Some(&longer), boot),
        "the id with a byte behind it"
    );
}

const GONE: &str = "cell-unstopped held this boot's id before this start took its memory, and no mark of this \
                    boot was read under the owner lock: this start ends here; the next start reads the mark \
                    again";

#[test]
fn a_start_that_read_the_mark_before_its_memory_ends_where_the_mark_is_gone_under_the_lock() {
    let place = Place::new("0000:c9:0f.0");
    let state = place.rig.setup.state.as_path();
    let looked = || marked_ahead(state, place.shown());
    let ended = |ahead: &Ahead| {
        let double = Double::over(Scene::killed());
        let left = read_behind(&place, &double, place.shown(), Place::bound(), ahead);
        assert_eq!(double.log(), [""; 0], "no mark stands: no controller call");
        left
    };
    assert_eq!(
        looked(),
        Ahead::Read(Ok(false)),
        "no entry at the mark's name"
    );
    fs::write(place.mark(), EARLIER).unwrap();
    assert_eq!(looked(), Ahead::Read(Ok(false)), "another boot's id");
    fs::remove_file(place.mark()).unwrap();

    place.killed();
    let second = looked();
    assert_eq!(second, Ahead::Read(Ok(true)), "the running boot's id");
    let double = Double::over(Scene::killed());
    let first = read(&place, &double, place.shown(), Place::bound());
    assert_eq!(
        first.marked,
        Some(lifted_bare(LIFTED, &place)),
        "the first start"
    );
    assert_eq!(place.standing(), None, "the first start's proof lifted it");
    let late = Read {
        marked: Some(GONE.to_owned()),
        ..ADMITTED
    };
    assert_eq!(
        ended(&second),
        late,
        "the start that took its memory under the mark ends, with the lock held and no mark standing"
    );

    fs::create_dir(place.mark()).unwrap();
    let unread = looked();
    fs::remove_dir(place.mark()).unwrap();
    for (look, unread) in [
        ("an entry that does not read", unread),
        ("a boot that does not read", marked_ahead(state, None)),
    ] {
        let line = ended(&unread).marked.expect(look);
        let opens = "cell-unstopped did not read before this start took its memory (";
        let closes = "), and no mark of this boot was read under the owner lock: this start ends here; the \
                      next start reads the mark again";
        assert!(
            line.starts_with(opens) && line.ends_with(closes),
            "{look}: {line}"
        );
    }

    assert_eq!(ended(&looked()), ADMITTED, "the next start goes on");
}

#[test]
fn a_refused_start_under_the_mark_names_the_directory_the_files_and_their_bytes_and_leaves_them() {
    let place = Place::new("0000:c9:10.0");
    place.killed();
    let dead = place.held(2, 8192);
    let (left, _) = refused(&place, Scene::killed(), place.shown(), None);
    let owner = dead.parent().unwrap().display();
    let stands = format!(
        "; 2 files of 16384 bytes in length stand in {owner} and stay while the pool stays mounted and \
         the files are left; reboot"
    );
    let unmarked = line("the mapped device entry carries no mark of the instance its bind bound");
    assert_eq!(left.line, unmarked.replace("; reboot", &stands));
    assert!(left.mark_kept, "the refusal keeps the mark");
    assert_eq!(left.controller_calls, 0, "and calls no controller");
    let names = |dir: &Path| {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&dead), ["arena", "library-0"], "the files stand");
}

fn lifted_bare(line: &str, place: &Place) -> String {
    let pool = place.pool();
    let words = format!(
        "; no file of an earlier start stood under {}, and what one left under another mount stays until the \
         host boots; the next start",
        pool.display()
    );
    line.replace("; the next start", &words)
}

fn lifted_with(words: &str) -> String {
    LIFTED.replace("; the next start", &format!("{words}; the next start"))
}

fn count(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, Iterator::count)
}

#[test]
fn a_proven_lift_gives_back_the_files_of_each_earlier_start_and_leaves_another_owner_s() {
    let place = Place::new("0000:c9:11.0");
    let lock = &place.rig.setup.lock;
    place.killed();
    let (first, second) = (place.held(3, 4096), place.held(2, 8192));
    assert_ne!(first, second, "two starts, a directory each");
    let other = place.pool().join("kestrike-held-1-2");
    fs::create_dir_all(other.join("0")).unwrap();
    fs::write(other.join("0/arena"), [0; 64]).unwrap();

    let double = Double::over(Scene::killed());
    let lifted = read(&place, &double, place.shown(), Place::bound());
    let words =
        "; 5 files of 28672 bytes in length of this owner's earlier starts went back to the pool";
    assert_eq!(lifted.marked, Some(lifted_with(words)));
    assert_eq!(place.standing(), None, "the mark is removed");
    assert!(!first.exists() && !second.exists(), "both starts' files go");
    assert_eq!(count(&other.join("0")), 1, "another owner's file stays");

    let next = lock.held_memory(&place.pool()).unwrap();
    next.mapped("arena", 4096, |_| Ok(())).unwrap();
    assert_eq!(count(next.path()), 1, "the next start holds its own");
}

fn names(dir: &Path) -> Vec<String> {
    let listed = fs::read_dir(dir).into_iter().flatten();
    let name = |entry: io::Result<fs::DirEntry>| entry.unwrap().file_name().into_string().unwrap();
    let mut names: Vec<_> = listed.map(name).collect();
    names.sort();
    names
}

#[test]
fn a_lift_keeps_the_files_of_a_start_whose_lock_is_held_and_of_one_that_made_none() {
    let place = Place::new("0000:c8:1d.0");
    place.killed();
    let dead = place.held(2, 4096);
    let living = place.rig.setup.lock.held_memory(&place.pool()).unwrap();
    living.mapped("arena", 4096, |_| Ok(())).unwrap();
    let library = fs::File::open(living.path()).unwrap();
    (library.try_lock())
        .expect("the native library locks the directory of its huge pages in its start");
    drop(library);
    let older = place.held(1, 4096);
    fs::set_permissions(&older, fs::Permissions::from_mode(0o700)).unwrap();
    let unfilled = place.rig.setup.lock.held_memory(&place.pool()).unwrap();

    let double = Double::over(Scene::killed());
    let left = read(&place, &double, place.shown(), Place::bound());
    assert_eq!(names(living.path()), ["arena"], "a living start's names");
    assert_eq!(names(&older), ["arena"], "a start of a build with no lock");
    assert!(unfilled.path().exists(), "a living start with no file yet");
    assert!(!dead.exists(), "the ended start's files go");
    let line = left.marked.expect("the start ends with the lift's line");
    let words = "; 2 files of 8192 bytes in length of this owner's earlier starts went back";
    assert!(
        line.contains(words) && line.contains("no lock shows that its start ended"),
        "{line}"
    );
    assert_eq!(place.standing(), None, "the mark is removed");
}

fn lifted_line(place: &Place) -> String {
    line_of(place, &Ahead::Read(Ok(false)))
}

/// The line of a lift by a start of several owners.
fn several_line(place: &Place) -> String {
    line_of(place, &Ahead::Untaken)
}

fn line_of(place: &Place, ahead: &Ahead) -> String {
    let double = Double::over(Scene::killed());
    let left = read_behind(place, &double, place.shown(), Place::bound(), ahead);
    assert_eq!(place.standing(), None, "the mark is removed");
    left.marked.expect("the start ends with the lift's line")
}

#[test]
fn a_dead_process_s_ranges_go_back_whole_whatever_count_of_owners_starts_next() {
    for (bdf, dead, next) in [
        ("0000:ca:1b.0", 2, 4),
        ("0000:ca:1a.0", 2, 1),
        ("0000:c8:19.0", 4, 1),
    ] {
        let place = Place::new(bdf);
        place.killed();
        let start = place.held_by_range(dead);
        assert_eq!(names(&start).len(), dead as usize, "premise: a range each");
        let line = lifted_line(&place);
        let words = format!("; {dead} files of {} bytes in length", dead * 4096);
        assert!(line.contains(&words) && !line.contains(" stay: "), "{line}");
        assert!(!start.exists(), "{dead} owners' files are gone");
        let laid = place.laid(next);
        assert!(laid.range(next - 1).is_some() && laid.range(next).is_none());
    }
}

#[test]
fn a_range_with_no_free_lock_keeps_every_file_of_its_start() {
    let place = Place::new("0000:c8:18.0");
    place.killed();
    let living = place.laid(2);
    let range = living.range(0).unwrap().made().unwrap().path().to_owned();
    let start = range.parent().unwrap();
    living.killed_but(1);
    let line = several_line(&place);
    let words = "owner.1: no lock shows that its start ended";
    assert!(line.contains(words), "{line}");
    for range in ["owner.0", "owner.1"] {
        assert_eq!(
            names(&start.join(range)),
            ["arena"],
            "{range}: a lock is held"
        );
    }

    let place = Place::new("0000:c8:16.0");
    place.killed();
    let older = place.held_by_range(2);
    let bare = fs::Permissions::from_mode(0o700);
    fs::set_permissions(older.join("owner.1"), bare).unwrap();
    let line = lifted_line(&place);
    assert!(line.contains(words), "{line}");
    for range in ["owner.0", "owner.1"] {
        assert_eq!(
            names(&older.join(range)),
            ["arena"],
            "{range}: one made no lock"
        );
    }
}

#[test]
fn a_process_killed_between_two_ranges_lays_leaves_what_the_next_lift_gives_back() {
    let place = Place::new("0000:c8:17.0");
    place.killed();
    let one = place.held_by_range(1);
    let between = place.held_by_range(1);
    fs::create_dir(between.join("owner.1")).unwrap();
    let bare = fs::Permissions::from_mode(0o700);
    fs::set_permissions(between.join("owner.1"), bare).unwrap();
    place.card(1);
    let line = lifted_line(&place);
    let words = "; 2 files of 8192 bytes in length";
    assert!(line.contains(words) && !line.contains(" stay: "), "{line}");
    assert!(!one.exists() && !between.exists());
}

#[test]
fn a_start_killed_at_any_step_of_the_removal_leaves_the_mark_and_the_next_one_ends_it() {
    let place = Place::new("0000:c8:1c.0");
    let other = place.pool().join("kestrike-held-1-2/0");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("arena"), [0; 64]).unwrap();
    let lift = || {
        let double = Double::over(Scene::killed());
        read(&place, &double, place.shown(), Place::bound()).marked
    };
    let mut kills = 0;
    loop {
        place.killed();
        let mark = place.standing();
        let dead = [place.held(2, 4096), place.held_by_range(2)];
        crate::bind::KILLED_AT.set(Some(kills));
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(lift));
        crate::bind::KILLED_AT.set(None);
        if ran.is_ok() {
            assert!(place.standing().is_none() && dead.iter().all(|start| !start.exists()));
            break;
        }
        assert_eq!(place.standing(), mark, "step {kills}: the mark stands");
        let line = lift().expect("the next start ends with the lift's line");
        assert!(
            line.ends_with("; the next start goes on"),
            "step {kills}: {line}"
        );
        assert!(!line.contains(" stay: "), "step {kills}: {line}");
        assert_eq!(
            place.standing(),
            None,
            "step {kills}: the next start lifts it"
        );
        assert!(
            dead.iter().all(|start| !start.exists()),
            "step {kills}: no file is left"
        );
        assert_eq!(
            names(&other),
            ["arena"],
            "step {kills}: another owner's file"
        );
        kills += 1;
    }
    assert_eq!(
        kills,
        4 + 4 + 1,
        "four files, four directories and the mark"
    );
}

/// The end of an owner on a listed host whose stop of a device was not proven, and of its process.
fn left_unproven(place: &Place) -> PathBuf {
    wired(place);
    let pool = place.pool();
    let mut lock = &place.rig.setup.lock;
    let up = |lock: &mut &OwnerLock| {
        let files = lock.held_memory(&pool).unwrap();
        for (name, len) in [("arena", 8192), ("library-0", 4096)] {
            files.mapped(name, len, |_| Ok(())).unwrap();
        }
        Custody::Left(files.killed())
    };
    match guarded(&mut lock, Some(&place.boot), true, up) {
        Ok((Custody::Left(files), None)) => files,
        _ => panic!("an unproven stop leaves the start"),
    }
}

fn start_over(place: &Place, function: port::Scene) -> Option<String> {
    let double = Double::over(Scene::killed());
    let device = port::Double::over(function);
    let (wired, clear) = (Wired::over(&device), Ahead::Read(Ok(false)));
    read_wired(place, &double, Some(&wired), place.shown(), &clear).marked
}

#[test]
fn an_owner_that_ended_with_a_stop_unproven_is_lifted_by_its_next_start_and_the_one_behind_it_serves()
 {
    let place = Place::new("0000:c8:1b.0");
    let left = left_unproven(&place);
    assert!(place.standing().is_some(), "the mark stays");
    assert_eq!(names(&left), ["arena", "library-0"], "the files stay");

    let words =
        "; 2 files of 12288 bytes in length of this owner's earlier starts went back to the pool";
    let lifted = LIFTED_EACH.replace("; the next start", &format!("{words}; the next start"));
    assert_eq!(start_over(&place, port::Scene::killed()), Some(lifted));
    assert_eq!((place.standing(), left.exists()), (None, false));

    assert_eq!(start_over(&place, port::Scene::killed()), None);
    let mut lock = &place.rig.setup.lock;
    let served = guarded(&mut lock, Some(&place.boot), true, |_| {
        let mut registration = registration_tests::registered(&place.rig.env, &place.rig.arena);
        let pending = place.rig.checked(&mut registration);
        assert!(place.standing().is_some(), "the start serves under a mark");
        released(Handed::Pending(pending), registration);
        Custody::Released(calls().contains(&Call::Connect))
    });
    assert!(matches!(served, Ok((Custody::Released(true), None))));
    assert_eq!(place.standing(), None);
}

#[test]
fn an_owner_that_ended_with_a_stop_unproven_over_a_card_that_never_answers_waits_for_the_reboot() {
    let place = Place::new("0000:c8:1a.0");
    let left = left_unproven(&place);
    let mark = place.standing();
    for start in ["the next start", "the start behind it"] {
        let mut mute = port::Scene::killed();
        mute.starts = None;
        let line = start_over(&place, mute).expect("the start is refused");
        let why = "the network function at 0000:00:06.0: step 6 (the device's reset): reset in progress stayed \
                   clear in DEV_STS for 2s; 2 files of 12288 bytes in length stand in ";
        assert!(line.contains(why), "{start}: {line}");
        assert!(
            line.ends_with("; reboot the host before the next start"),
            "{start}: {line}"
        );
        assert_eq!(place.standing(), mark, "{start}: the mark stands");
        assert_eq!(names(&left), ["arena", "library-0"], "{start}: the files");
    }
}

#[test]
fn a_refused_proof_gives_back_no_file_of_an_earlier_start() {
    let place = Place::new("0000:c9:1f.0");
    place.killed();
    wired(&place);
    let dead = place.held(2, 4096);
    let mut controller = Scene::killed();
    controller.unopened = Some(|| Unopened::Busy);
    let left = refused_pair(&place, controller, port::Scene::killed());
    assert!(left.refused.mark_kept, "the controller is refused");
    assert_eq!(count(&dead), 2, "the controller is refused");

    let mut function = port::Scene::killed();
    function.ends = None;
    let left = refused_pair(&place, Scene::killed(), function);
    assert!(left.refused.mark_kept, "the network function is refused");
    assert_eq!(count(&dead), 2, "behind one certificate of two");
}

/// A start of several owners lifts ahead of the host's table and of every owner's memory. Its scan finds nothing in an
/// empty pool, as behind a changed mount, and the files of the other mount can still hold the host's pages: so the line
/// makes the next start's way a condition and names the boot.
#[test]
fn a_lift_by_a_start_that_took_no_memory_ahead_of_it_says_so() {
    let place = Place::new("0000:c8:14.0");
    place.killed();
    let line = LIFTED.replace("took its memory ahead of", "took no memory ahead of");
    let bare = lifted_bare(&line, &place);
    assert_eq!(
        several_line(&place),
        format!("{bare} where the pool has room for it")
    );
}

#[test]
fn a_start_s_files_that_do_not_go_are_named_in_the_line_and_the_mark_is_lifted_all_the_same() {
    for (bdf, several) in [("0000:c8:1e.0", false), ("0000:c8:12.0", true)] {
        let place = Place::new(bdf);
        place.killed();
        let dead = [(); 4].map(|()| place.held(1, 4096));
        let starts = dead[0].parent().unwrap();
        let mut listed = fs::read_dir(starts).unwrap();
        let stuck = listed.next().unwrap().unwrap().path();
        fs::create_dir(stuck.join("no-file")).unwrap();
        let mode = || fs::metadata(&stuck).unwrap().mode() & 0o7777;
        let ahead = mode();

        let (line, act) = match several {
            false => (lifted_line(&place), "(os error 21); the next start goes on"),
            true => (
                several_line(&place),
                "(os error 21); the next start goes on where the pool has room for it",
            ),
        };
        let gone = format!(
            "; 3 files of 12288 bytes in length of this owner's earlier starts went back to the pool; files of \
             this owner's earlier starts under {} stay: ",
            place.pool().display()
        );
        assert!(line.contains(&gone) && line.ends_with(act), "{line}");
        assert_eq!(mode(), ahead, "{line}");
        let stand: Vec<&PathBuf> = dead.iter().filter(|start| start.exists()).collect();
        assert_eq!(stand, [&stuck], "the others go");
    }
}

const ENI: &str = "0000:00:06.0";
const LIFTED_EACH: &str = "cell-unstopped held this boot's id, and the proofs of a quiet controller and of each recorded \
                           network function lifted it: this start took its memory ahead of the proofs and ends here; \
                           the next start goes on";

fn wired(place: &Place) {
    let mut recorded = place.rig.setup.lock.mappings().unwrap();
    recorded.eni = Some(crate::bind::mappings_tests::eni(1));
    recorded
        .write(&place.rig.setup.state.join("mappings"))
        .unwrap();
    stamp_mark(place.rig.setup.host(), ENI, MARK);
    stated(place, Place::bound());
}

#[derive(Debug, PartialEq, Eq)]
struct Pair {
    refused: Refused,
    controller_writes: Vec<u32>,
    port_log: Vec<&'static str>,
    port_writes: Vec<u32>,
}

fn refused_pair(place: &Place, scene: Scene, function: port::Scene) -> Pair {
    let planted = place.standing();
    let (double, device) = (Double::over(scene), port::Double::over(function));
    let wired = Wired::over(&device);
    let clear = Ahead::Read(Ok(false));
    let left = read_wired(place, &double, Some(&wired), place.shown(), &clear);
    assert_eq!(left.native_at_lift.unwrap_or(0), 0, "no native call");
    let refused = Refused {
        line: left.marked.expect("the start ends marked"),
        controller_calls: double.log().len(),
        native_calls: calls().len(),
        mark_kept: planted.is_some() && place.standing() == planted,
    };
    Pair {
        refused,
        controller_writes: double.writes(),
        port_log: device.log(),
        port_writes: device.writes(),
    }
}

pub(crate) struct NextOwner(Place);

impl NextOwner {
    pub(crate) fn over(bdf: &str, state: &Path) -> Self {
        let mut place = Place::new(bdf);
        wired(&place);
        let setup = &mut place.rig.setup;
        fs::copy(setup.state.join("mappings"), state.join("mappings")).unwrap();
        setup.lock = OwnerLock::acquire(state).unwrap();
        setup.state = state.to_owned();
        Self(place)
    }

    pub(crate) fn pool(&self) -> PathBuf {
        self.0.pool()
    }

    pub(crate) fn held(&self) -> (&Host, &OwnerLock) {
        (self.0.rig.setup.host(), &self.0.rig.setup.lock)
    }

    pub(crate) fn start(&self, answers: bool) -> Option<String> {
        let mut function = port::Scene::killed();
        if !answers {
            function.ends = None;
        }
        let (double, device) = (Double::over(Scene::killed()), port::Double::over(function));
        let (wired, clear) = (Wired::over(&device), Ahead::Read(Ok(false)));
        read_wired(&self.0, &double, Some(&wired), self.0.shown(), &clear).marked
    }
}

#[test]
fn a_start_under_a_mark_lifts_it_behind_a_certificate_of_each_recorded_function() {
    let place = Place::new("0000:c9:12.0");
    place.killed();
    wired(&place);
    let (double, device) = (
        Double::over(Scene::killed()),
        port::Double::over(port::Scene::killed()),
    );
    let function = Wired::over(&device);
    let clear = Ahead::Read(Ok(false));
    let first = read_wired(&place, &double, Some(&function), place.shown(), &clear);
    let lifted = Read {
        marked: Some(lifted_bare(LIFTED_EACH, &place)),
        native_at_lift: Some(0),
        address_locked: vec![true, true],
    };
    assert_eq!(first, lifted, "the start that lifted the mark ends there");
    assert_eq!(
        function.locked.take(),
        [true, true],
        "the network function's address is locked through its proof"
    );
    assert_eq!(double.log(), ORDER[..CALLS], "the controller's proof");
    assert_eq!(double.writes(), [DISABLED]);
    assert_eq!(device.log(), port::calls(), "the network function's proof");
    assert_eq!(device.writes(), port::WRITES);
    assert_eq!(place.standing(), None, "the mark is removed");

    let (again, quiet) = (
        Double::over(Scene::killed()),
        port::Double::over(port::Scene::killed()),
    );
    let function = Wired::over(&quiet);
    let second = read_wired(&place, &again, Some(&function), place.shown(), &clear);
    assert_eq!(second, ADMITTED, "the next start meets no mark");
    assert_eq!((again.log().len(), quiet.log().len()), (0, 0));
}

#[test]
fn a_record_of_two_functions_keeps_the_mark_where_either_proof_is_refused() {
    let busy = Place::new("0000:c9:13.0");
    busy.killed();
    wired(&busy);
    let mut scene = Scene::killed();
    scene.unopened = Some(|| Unopened::Busy);
    let why = "step 3 (the function's device file): the group has another holder";
    let expected = Pair {
        refused: kept(why, 3),
        controller_writes: vec![],
        port_log: vec![],
        port_writes: vec![],
    };
    assert_eq!(
        refused_pair(&busy, scene, port::Scene::killed()),
        expected,
        "the controller's proof is refused: the network function is not opened"
    );

    let shape = Place::new("0000:c9:14.0");
    shape.killed();
    wired(&shape);
    let mut function = port::Scene::killed();
    function.flr = false;
    let why = "the network function at 0000:00:06.0: step 2 (the function's shape): the \
               function-level-reset bit reads clear";
    let expected = Pair {
        refused: kept(why, CALLS),
        controller_writes: vec![DISABLED],
        port_log: port::ORDER[..2].to_vec(),
        port_writes: vec![],
    };
    assert_eq!(
        refused_pair(&shape, Scene::killed(), function),
        expected,
        "the controller is certified and the network function is unproven"
    );

    let held = Place::new("0000:c9:15.0");
    held.killed();
    wired(&held);
    let mut function = port::Scene::killed();
    function.unopened = Some(|| Unopened::Busy);
    let why = "the network function at 0000:00:06.0: step 3 (the function's device file): the group has \
               another holder";
    let left = refused_pair(&held, Scene::killed(), function);
    assert_eq!(left.refused, kept(why, CALLS));
    assert_eq!(left.port_writes, [0; 0], "a held function takes no write");

    let stuck = Place::new("0000:c9:16.0");
    stuck.killed();
    wired(&stuck);
    let mut function = port::Scene::killed();
    function.ends = None;
    let why = "the network function at 0000:00:06.0: step 6 (the device's reset): reset in progress stayed \
               set in DEV_STS for 2s";
    let left = refused_pair(&stuck, Scene::killed(), function);
    assert_eq!(left.refused, kept(why, CALLS));
    assert_eq!(left.port_writes, port::WRITES);
}

#[test]
fn a_refused_claim_of_the_network_function_calls_neither_function_and_keeps_the_mark() {
    let uncalled = |why: &str| Pair {
        refused: kept(why, 0),
        controller_writes: vec![],
        port_log: vec![],
        port_writes: vec![],
    };
    let refused = |place: &Place| refused_pair(place, Scene::killed(), port::Scene::killed());

    let unmarked = Place::new("0000:c9:17.0");
    let function = crate::bind::mappings_tests::eni(1);
    let claimed = PortClaim::acquire(unmarked.rig.setup.host(), &function, None).map(drop);
    assert_eq!(
        claimed.map_err(|error| format!("{error:?}")),
        Err("Identity(Unmarked)".to_owned()),
        "a function with no recorded mark"
    );
    assert!(!second_refused(&unmarked, ENI), "and its lock is not taken");

    let other = Place::new("0000:c9:18.0");
    other.killed();
    wired(&other);
    stamp_mark(other.rig.setup.host(), ENI, MARK + 1);
    let why = "the network function's bound claim: Identity(Instance)";
    assert_eq!(
        refused(&other),
        uncalled(why),
        "another instance's function"
    );

    let model = Place::new("0000:c9:19.0");
    model.killed();
    wired(&model);
    stamp_pci(model.rig.setup.host(), ENI, (0x1d0f, 0x8061));
    let why = "the network function's bound claim: Identity(Pci { read: Some((7439, 32865)) })";
    assert_eq!(refused(&model), uncalled(why), "another device's PCI pair");

    let held = Place::new("0000:c9:1a.0");
    held.killed();
    wired(&held);
    let locks = held.rig.setup.host().under_root(Path::new(DEVICE_LOCKS));
    let address = DeviceLock::acquire(&locks, ENI).unwrap();
    let why = "the network function's bound claim: DeviceLock(WouldBlock)";
    assert_eq!(refused(&held), uncalled(why), "another holder of the lock");
    drop(address);
}

#[test]
fn the_loop_takes_a_certificate_of_each_network_function_and_ends_at_the_first_refusal() {
    let functions: Vec<EniBinding> = ["0000:00:06.0", "0000:00:07.0", "0000:00:08.0"]
        .into_iter()
        .map(|bdf| {
            let mut function = crate::bind::mappings_tests::eni(1);
            function.eni.bdf = bdf.to_owned();
            function
        })
        .collect();
    let asked = RefCell::new(Vec::new());
    let proved = |refused: Option<&str>, silent: Option<&str>| {
        asked.borrow_mut().clear();
        let recorded = functions
            .iter()
            .map(|function| (function, InstanceMark::of(MARK)));
        port_certificates(recorded, |function, mark, lift| {
            let at = function.eni.bdf.as_str();
            asked.borrow_mut().push(at.to_owned());
            if silent == Some(at) {
                return Ok(());
            }
            let mut scene = port::Scene::killed();
            scene.flr = refused != Some(at);
            let double = port::Double::over(scene);
            quiet_port::admitted(&double, mark, |interval| double.paused(interval), lift)
        })
        .map(|certificates| certificates.len())
    };
    assert_eq!(proved(None, None), Ok(3), "one certificate a function");
    assert_eq!(asked.borrow().len(), 3);
    let why = "the network function at 0000:00:07.0: step 2 (the function's shape): the \
               function-level-reset bit reads clear";
    assert_eq!(proved(Some("0000:00:07.0"), None), Err(why.to_owned()));
    assert_eq!(*asked.borrow(), ["0000:00:06.0", "0000:00:07.0"]);
    let why = "the proof of the network function at 0000:00:08.0 handed on no certificate";
    assert_eq!(proved(None, Some("0000:00:08.0")), Err(why.to_owned()));
}

#[test]
fn the_removal_s_certificates_are_held_to_the_functions_the_record_names() {
    let place = Place::new("0000:c9:1b.0");
    let mut alone = place.rig.setup.lock.mappings().unwrap();
    alone.marks.nvme = Place::bound();
    let mut pair = alone.clone();
    pair.eni = Some(crate::bind::mappings_tests::eni(1));
    pair.marks.eni = Place::bound();
    let made = |record: &Mappings, ports: usize| {
        let ports = (0..ports).map(|_| port_certificate()).collect();
        Proven::for_record(record, &[], certificate(&place, MARK), ports).is_some()
    };
    let cover = [0, 1, 2].map(|ports| (made(&alone, ports), made(&pair, ports)));
    assert_eq!(cover, [(true, false), (false, true), (false, false)]);

    let changed = |change: fn(&mut Mappings)| {
        let mut record = pair.clone();
        change(&mut record);
        record
    };
    for (record, what) in [
        (
            changed(|record| record.eni.as_mut().unwrap().eni.bdf = "0000:00:07.0".to_owned()),
            "a network function at another address",
        ),
        (
            changed(|record| record.marks.eni = Some(InstanceMark::of(MARK + 1))),
            "another network function at the address",
        ),
        (
            changed(|record| record.marks.eni = None),
            "a network function whose mark the record does not state",
        ),
        (
            changed(|record| record.nvme.as_mut().unwrap().bdf = "0000:c9:1e.0".to_owned()),
            "a volume at another address",
        ),
        (
            changed(|record| record.marks.nvme = Some(InstanceMark::of(MARK + 1))),
            "another volume at the address",
        ),
    ] {
        assert!(!made(&record, 1), "{what}");
    }
}

const EXCHANGED: &str = "step 3 (the function's device file): the function behind the open shows another instance \
                         mark than its bind recorded";

#[test]
fn a_function_exchanged_between_its_claim_and_its_open_is_refused_behind_the_open_with_nothing_written()
 {
    let controller = Place::new("0000:c9:1c.0");
    controller.killed();
    controller.exchanged.set(true);
    let shown = controller.shown();
    assert_eq!(
        refused(&controller, Scene::killed(), shown, Place::bound()),
        (kept(EXCHANGED, 3), vec![]),
        "the volume's controller, exchanged at the open of its device file"
    );

    let function = Place::new("0000:c9:1d.0");
    function.killed();
    wired(&function);
    let mut scene = port::Scene::killed();
    scene.mark_behind_open = Some(MARK + 1);
    let why = format!("the network function at 0000:00:06.0: {EXCHANGED}");
    let expected = Pair {
        refused: kept(&why, CALLS),
        controller_writes: vec![DISABLED],
        port_log: port::ORDER[..4].to_vec(),
        port_writes: vec![],
    };
    assert_eq!(
        refused_pair(&function, Scene::killed(), scene),
        expected,
        "the network function, exchanged at the open of its device file"
    );
}

struct Ranges {
    line: String,
    files: Vec<Vec<String>>,
    mark_kept: bool,
    port_log: Vec<&'static str>,
    locked: Vec<bool>,
}

fn lifted_over_ranges(
    bdf: &str,
    ranges: u32,
    function: port::Scene,
    cards: impl FnOnce(&Place) -> Option<OwnerLock>,
) -> Ranges {
    let place = Place::new(bdf);
    place.killed();
    stated(&place, Place::bound());
    let start = place.held_by_range(ranges);
    let planted = place.standing();
    let _living = cards(&place);
    let (double, device) = (Double::over(Scene::killed()), port::Double::over(function));
    let wired = Wired::over(&device);
    let clear = Ahead::Read(Ok(false));
    let read = read_wired(&place, &double, Some(&wired), place.shown(), &clear);
    Ranges {
        line: read.marked.expect("the start ends with a line"),
        files: (0..ranges)
            .map(|range| names(&start.join(format!("owner.{range}"))))
            .collect(),
        mark_kept: planted.is_some() && place.standing() == planted,
        port_log: device.log(),
        locked: wired.locked.take(),
    }
}

#[test]
fn a_lift_behind_a_process_of_ranges_takes_the_certificate_of_the_function_an_owner_s_record_names()
{
    let lifted = lifted_over_ranges("0000:ca:0a.0", 2, port::Scene::killed(), |_| None);
    assert!(
        lifted
            .line
            .starts_with(LIFTED_EACH.split(" and ends here").next().unwrap())
    );
    assert_eq!(
        lifted.port_log,
        port::calls(),
        "the owner's function is proven"
    );
    assert_eq!(
        lifted.locked,
        [true, true],
        "the function's address is locked through its proof"
    );
    assert!(
        !lifted.mark_kept && lifted.files.iter().all(Vec::is_empty),
        "the mark is lifted and the range's file goes back: {}",
        lifted.line
    );
}

#[test]
fn a_lift_that_lacks_an_owner_s_record_lock_claim_or_certificate_keeps_every_range_s_files_and_the_mark()
 {
    let kept = |lifted: Ranges, why: &str| {
        assert!(lifted.line.contains(why), "{}", lifted.line);
        assert!(lifted.mark_kept, "the mark is kept: {why}");
        assert!(
            lifted.files.iter().all(|files| files == &["arena"]),
            "each range's file stays: {why}: {:?}",
            lifted.files
        );
    };
    let rewritten = |place: &Place, change: fn(&mut Mappings)| {
        let path = place.card(1).join("mappings");
        let mut record = Mappings::read(&path).unwrap();
        change(&mut record);
        record.write(&path).unwrap();
        None
    };
    let unrecorded = lifted_over_ranges("0000:ca:0b.0", 2, port::Scene::killed(), |place| {
        fs::remove_dir_all(place.card(1)).unwrap();
        None
    });
    assert!(unrecorded.port_log.is_empty(), "no function is touched");
    let why = "owner 1 of the earlier process: the lock of its state directory ";
    kept(unrecorded, why);

    let living = lifted_over_ranges("0000:ca:0c.0", 2, port::Scene::killed(), |place| {
        Some(OwnerLock::acquire(&place.card(0)).unwrap())
    });
    let why = "owner 0 of the earlier process: the lock of its state directory ";
    kept(living, why);

    let unmarked = lifted_over_ranges("0000:ca:0d.0", 2, port::Scene::killed(), |place| {
        rewritten(place, |record| record.marks.eni = None)
    });
    let why = "owner 1 of the earlier process: its network function at 0000:00:06.0 carries no mark of the \
               instance its bind bound";
    kept(unmarked, why);

    let unclaimed = lifted_over_ranges("0000:ca:0f.0", 2, port::Scene::killed(), |place| {
        rewritten(place, |record| {
            record.eni.as_mut().unwrap().eni.bdf = "0000:00:07.0".to_owned();
        })
    });
    let why =
        "owner 1 of the earlier process: the bound claim of its network function at 0000:00:07.0: ";
    kept(unclaimed, why);

    let mut shape = port::Scene::killed();
    shape.flr = false;
    let refused = lifted_over_ranges("0000:c9:0e.0", 2, shape, |_| None);
    let why = "owner 0 of the earlier process: the network function at 0000:00:06.0: step 2 (the function's \
               shape): the function-level-reset bit reads clear";
    kept(refused, why);
}

/// Each file below `start`, a range's under its `owner.<k>`, with its own length.
fn sized(start: &Path) -> Vec<(String, u64)> {
    let mut found = Vec::new();
    for name in names(start) {
        let at = start.join(&name);
        if !at.is_dir() {
            found.push((name, fs::metadata(&at).unwrap().len()));
            continue;
        }
        for file in names(&at) {
            let len = fs::metadata(at.join(&file)).unwrap().len();
            found.push((format!("{name}/{file}"), len));
        }
    }
    found
}

/// THE CLEAR WAITS FOR THE CARD'S PROOF. A killed process of two ranges leaves its list and two files of the
/// library in its start's directory and an arena in each range's, each of a length of its own. The next start
/// certifies the controller and asks the card, whose reset does not end: the start is refused, each of the
/// five files stands under its name at its length, the list among them, and the mark stands with its inode
/// and its bytes. The start behind it, over a card that answers, gives the same five files back, 43,008
/// bytes by the lengths above, and lifts the mark.
///
/// The case rejects a clear that runs behind the controller's certificate alone, which leaves no file behind
/// the refused start, and a clear that cuts a file and leaves its name, which the lengths show.
#[test]
fn the_clear_of_an_earlier_start_waits_for_the_card_s_proof_with_each_file_at_its_length_and_the_mark()
 {
    let place = Place::new("0000:cb:0a.0");
    place.killed();
    stated(&place, Place::bound());
    let two = std::num::NonZeroU32::new(2).unwrap();
    for owner in 0..two.get() {
        place.card(owner);
    }
    let lock = &place.rig.setup.lock;
    let laid = lock.held_ranges(&place.pool(), two).unwrap();
    let library = laid.start().directory().unwrap();
    for (name, len) in [
        ("held-pages", 2048),
        ("library-0", 8192),
        ("library-1", 12288),
    ] {
        library.mapped(name, len, |_| Ok(())).unwrap();
    }
    for (k, len) in [(0, 4096), (1, 16384)] {
        let range = laid.range(k).unwrap().directory().unwrap();
        range.mapped("arena", len, |_| Ok(())).unwrap();
    }
    let start = laid.killed();
    let files = [
        ("held-pages", 2048),
        ("library-0", 8192),
        ("library-1", 12288),
        ("owner.0/arena", 4096),
        ("owner.1/arena", 16384),
    ]
    .map(|(name, len)| (name.to_owned(), len));
    assert_eq!(sized(&start), files, "premise: the killed start's files");
    let mark = place.standing();
    assert!(mark.is_some(), "premise: the killed start's mark");

    let mut stuck = port::Scene::killed();
    stuck.ends = None;
    let refused = start_over(&place, stuck).expect("the start is refused");
    let why = "owner 0 of the earlier process: the network function at 0000:00:06.0: step 6 (the device's \
               reset): reset in progress stayed set in DEV_STS for 2s";
    assert!(refused.contains(why), "{refused}");
    assert!(refused.ends_with("; reboot the host before the next start"));
    assert_eq!(sized(&start), files, "each file stands at its length");
    assert_eq!(place.standing(), mark, "the mark stands");

    let lifted = start_over(&place, port::Scene::killed()).expect("the lift's line");
    let back =
        "; 5 files of 43008 bytes in length of this owner's earlier starts went back to the pool";
    assert!(lifted.contains(back), "{lifted}");
    assert!(!start.exists(), "the start's directory is gone");
    assert_eq!(place.standing(), None, "the proof lifts the mark");
}

/// The scripted function `card` at the address `at`, which its certificate names.
struct Addressed<'c> {
    card: &'c port::Double,
    at: String,
}

impl quiet_port::Port for Addressed<'_> {
    type Config = <port::Double as quiet_port::Port>::Config;
    type Registers = <port::Double as quiet_port::Port>::Registers;

    fn config(&self) -> io::Result<Self::Config> {
        self.card.config()
    }

    fn registers(&self) -> Result<Self::Registers, Unopened> {
        self.card.registers()
    }

    fn mark(&self) -> Option<InstanceMark> {
        self.card.mark()
    }

    fn address(&self) -> &str {
        &self.at
    }
}

/// A killed process of two owners with a network function each. A function answers its proof where `quiet` says so,
/// and `left` holds whether the process's files are left in the pool. The second function stands in the record of
/// owner 1, or of owner 5 with no file left, where the records alone name it. The return is the start's line, the
/// functions asked, each range's files and whether the mark stands.
fn lifted_over_two_cards(
    bdf: &str,
    quiet: [bool; 2],
    left: bool,
) -> (String, Vec<String>, Vec<Vec<String>>, bool) {
    let place = Place::new(bdf);
    place.killed();
    stated(&place, Place::bound());
    let host = place.rig.setup.host();
    fs::create_dir_all(host.pci(SECOND)).unwrap();
    stamp_pci(host, SECOND, (0x1d0f, 0xec20));
    stamp_mark(host, SECOND, MARK);
    let record = place.card(if left { 1 } else { 5 }).join("mappings");
    let mut second = Mappings::read(&record).unwrap();
    second.eni.as_mut().unwrap().eni.bdf = SECOND.to_owned();
    second.write(&record).unwrap();
    let start = place.held_by_range(2);
    if !left {
        fs::remove_dir_all(start.parent().unwrap()).unwrap();
    }
    let planted = place.standing();
    let double = Double::over(Scene::killed());
    let functions = quiet.map(|quiet| {
        let mut scene = port::Scene::killed();
        scene.flr = quiet;
        port::Double::over(scene)
    });
    let asked = RefCell::new(Vec::new());
    let controller = |bound: Bound<'_>, lift: super::Lift<'_>| {
        let function = bound.on(|_| Exchanging {
            function: &double,
            exchange: None,
        });
        function.admitted(|interval| double.paused(interval), lift)
    };
    let port = |function: &EniBinding, mark: InstanceMark, lift: super::PortLift<'_>| {
        let at = function.eni.bdf.clone();
        let card = &functions[usize::from(at == SECOND)];
        asked.borrow_mut().push(at.clone());
        let addressed = Addressed { card, at };
        quiet_port::admitted(&addressed, mark, |interval| card.paused(interval), lift)
    };
    let (lock, clear) = (&place.rig.setup.lock, Ahead::Read(Ok(false)));
    let ended = under_mark(
        host,
        lock,
        place.shown(),
        &clear,
        &place.pool(),
        controller,
        port,
    );
    let files = [0, 1].map(|range| match start.join(format!("owner.{range}")) {
        gone if !gone.exists() => Vec::new(),
        standing => names(&standing),
    });
    (
        ended.expect_err("a start under the mark ends with a line"),
        asked.into_inner(),
        files.to_vec(),
        planted.is_some() && place.standing() == planted,
    )
}

const SECOND: &str = "0000:00:07.0";

#[test]
fn a_lift_behind_two_owners_with_a_card_each_gives_files_back_behind_the_certificates_of_both_cards_alone()
 {
    let (line, asked, files, stands) = lifted_over_two_cards("0000:ea:16.0", [true, true], true);
    assert_eq!(asked, [ENI, SECOND], "each owner's card is asked: {line}");
    assert!(
        !stands && files.iter().all(Vec::is_empty),
        "{line}: {files:?}"
    );
    for (bdf, quiet, named) in [
        (
            "0000:ea:17.0",
            [true, false],
            "owner 1 of the earlier process: ",
        ),
        (
            "0000:ea:18.0",
            [false, true],
            "owner 0 of the earlier process: ",
        ),
        (
            "0000:ea:19.0",
            [false, false],
            "owner 0 of the earlier process: ",
        ),
    ] {
        let (line, _, files, stands) = lifted_over_two_cards(bdf, quiet, true);
        assert!(line.contains(named), "{quiet:?}: {line}");
        assert!(stands, "{quiet:?}: the mark stays: {line}");
        assert_eq!(
            files,
            [["arena"], ["arena"]],
            "{quiet:?}: every range's file stays"
        );
    }
}

/// The pool was mounted again, or a person removed the ended process's files. The cards can write as before.
#[test]
fn a_lift_behind_two_owners_whose_files_are_gone_from_the_pool_asks_each_card_that_the_owners_record()
 {
    let gone = false;
    let (line, asked, _, stands) = lifted_over_two_cards("0000:ea:1a.0", [true, false], gone);
    assert_eq!(asked, [ENI, SECOND], "{line}");
    assert!(stands, "a card that shows no quiet keeps the mark: {line}");
    let (line, asked, _, stands) = lifted_over_two_cards("0000:ea:1b.0", [true, true], gone);
    assert_eq!(asked, [ENI, SECOND], "{line}");
    assert!(!stands, "both cards show quiet: {line}");
}

#[test]
fn a_lift_over_an_owner_s_record_that_names_no_function_of_this_boot_keeps_the_files_and_the_mark()
{
    let lifted = |bdf: &str, change: fn(&Path)| {
        lifted_over_ranges(bdf, 1, port::Scene::killed(), |place| {
            change(&place.card(1));
            None
        })
    };
    let garbled = lifted("0000:ea:1c.0", |state| {
        fs::write(state.join("mappings"), "no record").unwrap();
    });
    let opaque = lifted("0000:ea:1d.0", |state| {
        fs::remove_dir_all(state).unwrap();
        fs::write(state, "no directory").unwrap();
    });
    let linked = lifted("0000:ec:01.0", |state| {
        let led = state.with_file_name("one");
        fs::rename(state, &led).unwrap();
        symlink(led, state).unwrap();
    });
    let dangling = lifted("0000:ec:02.0", |state| {
        fs::remove_dir_all(state).unwrap();
        symlink("nowhere", state).unwrap();
    });
    let earlier = lifted("0000:ec:03.0", |state| {
        let path = state.join("mappings");
        let mut record = Mappings::read(&path).unwrap();
        record.boot = EARLIER.to_owned();
        record.write(&path).unwrap();
    });
    let unlisted = "/owner.1: a link or another entry that is no directory stands at its name; \
                    behind the reboot and ahead of the next start, remove that entry";
    for (lifted, why) in [
        (garbled, "owner 1 of the earlier process: its mappings: "),
        (opaque, unlisted),
        (linked, unlisted),
        (dangling, unlisted),
        (earlier, "/owner.1 where the next start serves no owner 1; "),
    ] {
        assert!(lifted.line.contains(why), "{}", lifted.line);
        assert!(
            lifted.mark_kept && lifted.files == [["arena"]],
            "{}",
            lifted.line
        );
        assert!(
            lifted.port_log.is_empty(),
            "no function is touched: {}",
            lifted.line
        );
    }
    let unrecorded = lifted("0000:ea:1e.0", |state| {
        fs::remove_file(state.join("mappings")).unwrap()
    });
    assert!(
        !unrecorded.mark_kept && unrecorded.files.iter().all(Vec::is_empty),
        "a directory that holds no record names no card: {}",
        unrecorded.line
    );
}

/// A person renames the drive's directory while a start holds its lock. No file stands in the pool, so the owners'
/// records alone name the functions.
#[test]
fn a_lift_in_a_directory_that_was_renamed_under_its_lock_reads_the_owners_below_it_and_keeps_the_mark()
 {
    let place = Place::new("0000:ea:1f.0");
    place.killed();
    stated(&place, Place::bound());
    place.card(0);
    let planted = place.standing();
    let state = &place.rig.setup.state;
    let aside = state.with_extension("aside");
    let (double, device) = (
        Double::over(Scene::killed()),
        port::Double::over(port::Scene::killed()),
    );
    let wired = Wired::over(&device);
    fs::rename(state, &aside).unwrap();
    let clear = Ahead::Read(Ok(false));
    let read = read_wired(&place, &double, Some(&wired), place.shown(), &clear);
    fs::rename(&aside, state).unwrap();
    let line = read.marked.expect("the start ends with a line");
    assert!(
        line.contains("owner 0 of the earlier process: the lock of its state directory "),
        "{line}"
    );
    assert!(
        planted.is_some() && place.standing() == planted,
        "the mark stays while an owner's function is not asked: {line}"
    );
}

/// The root was bound for four owners and the process serves two. In the boot of the four binds the lift asks every
/// function, the two that nobody served among them. Behind a reboot the owners that serve are bound again, and the
/// two spare records are of the earlier boot: they refuse the lift until each is released.
#[test]
fn a_lift_in_a_root_that_was_bound_for_more_owners_than_it_serves_asks_each_record_and_names_a_spare_one_s_release()
 {
    let killed = |bdf: &str, spare: fn(&Path)| {
        let place = Place::new(bdf);
        place.killed();
        stated(&place, Place::bound());
        let host = place.rig.setup.host();
        let functions: Vec<String> = (0..4).map(|k| format!("0000:00:1{k}.0")).collect();
        for (owner, bdf) in (0..).zip(&functions) {
            let state = place.card(owner);
            fs::create_dir_all(host.pci(bdf)).unwrap();
            stamp_pci(host, bdf, (0x1d0f, 0xec20));
            stamp_mark(host, bdf, MARK);
            let path = state.join("mappings");
            let mut record = Mappings::read(&path).unwrap();
            record.eni.as_mut().unwrap().eni.bdf = bdf.clone();
            record.write(&path).unwrap();
            if owner >= 2 {
                spare(&path);
            }
        }
        let start = place.held_by_range(2);
        let planted = place.standing();
        let double = Double::over(Scene::killed());
        let asked = RefCell::new(Vec::new());
        let controller = |bound: Bound<'_>, lift: super::Lift<'_>| {
            let function = bound.on(|_| Exchanging {
                function: &double,
                exchange: None,
            });
            function.admitted(|interval| double.paused(interval), lift)
        };
        let port = |function: &EniBinding, mark: InstanceMark, lift: super::PortLift<'_>| {
            let at = function.eni.bdf.clone();
            asked.borrow_mut().push(at.clone());
            let card = port::Double::over(port::Scene::killed());
            let addressed = Addressed { card: &card, at };
            quiet_port::admitted(&addressed, mark, |interval| card.paused(interval), lift)
        };
        let (lock, clear) = (&place.rig.setup.lock, Ahead::Read(Ok(false)));
        let pool = place.pool();
        let ended = under_mark(host, lock, place.shown(), &clear, &pool, controller, port);
        let line = ended.expect_err("a start under the mark ends with a line");
        let stands = planted.is_some() && place.standing() == planted;
        assert_eq!(
            stands,
            start.exists(),
            "the files stay with the mark: {line}"
        );
        (line, asked.into_inner() == functions, stands)
    };
    let (line, each, stands) = killed("0000:ec:04.0", |_| {});
    assert!(
        each && !stands,
        "the four functions are asked and the mark goes: {line}"
    );
    let (line, _, stands) = killed("0000:ec:05.0", |path| {
        let mut record = Mappings::read(path).unwrap();
        record.boot = EARLIER.to_owned();
        record.write(path).unwrap();
    });
    let act = "/owner.2 where the next start serves no owner 2; ";
    assert!(stands && line.contains(act), "{line}");
    let (line, _, stands) = killed("0000:ec:06.0", |path| fs::remove_file(path).unwrap());
    assert!(!stands, "a released directory names no function: {line}");
}
