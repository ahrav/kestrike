//! The cell's start under a stop mark of this boot: the proof of a quiet controller ahead of the environment, the mark's lift by that proof alone, the host's hugepage counts, and the cause of an environment that does not initialize.
//!
//! The cases run the start path's own function, `unmarked`, with the read a start makes of the mark, [`proved`], over the scripted controller of the proof's own cases, and with the environment's start behind [`pooled`], on a host rooted in a scratch directory. They hold twelve obligations:
//!
//! - ADMITTED-BEHIND-THE-PROOF: a start under a mark of this boot starts its environment only behind the proof's whole order, with the mark removed by the proof's last step and the lock of the controller's address given back.
//! - ASIDE-REFUSES: a start beside a mark of this boot at a name that a removal set the mark aside to, with a mark of this boot at the mark's own name or with none there, is refused ahead of the proof by the standing words behind the aside entry's path: the controller is not called, each entry stands with its bytes, and no environment starts.
//! - ONE-PASS: a start whose one pass of the custody check failed at a read of an entry aside is refused by that failure's own line, with no call of the controller, no entry changed and no environment started, also where a second pass would pass the entry or would refuse by a mark of this boot at the mark's own name.
//! - TWO-READS: the proof is made only where both reads of the mark's own name found a mark of this boot, the check's own and the admission's. A start whose two reads of that name disagree, in either direction, is refused by the line that says so, with no call of the controller and no environment started.
//! - REFUSED-WITH-THE-MARK: each refusal, of a step of the proof, of a competing lock or of a hugepage count, leaves the mark with its bytes and starts no environment, in a line that names what refused and ends with the standing words on the reboot.
//! - COMPETING-LOCK: a second incarnation, which holds the owner lock, and a bind, which holds the lock of the controller's address, each keep the proof from its first call of the controller.
//! - IDENTITY: a function at the recorded address whose PCI pair is not the record's, or cannot be read, is refused ahead of any call of it, with the mark kept.
//! - INSTANCE: On both boot-mark paths, start rejects an instance-mark mismatch before any controller call or environment startup. For a record without an instance mark, start preserves a current-boot mark and rejects the record on the marked path. On the unmarked path, start accepts that record if the PCI pair matches.
//! - HUGEPAGE-COUNTS: a count of hugepages outside a reserved pool that reads above 0, or reads as no count, refuses the proof, and refuses the environment of a start on a host with no IOMMU, which writes no mark.
//! - STANDING-READS: every other reading of the mark is as it was: no mark and another boot's mark pass with the mark untouched, a malformed mark refuses, and nothing but the proof's certificate reaches the removal of a mark of this boot.
//! - NAMED-CAUSE: a start whose environment's initialization fails is refused under `environment`, and the refusal's reason and the start's one line on the error stream hold the words by which the initialization's error names its cause.
//! - ONE-FORM: the names that the start form's check refuses as removal names of the stop mark, by `set_aside` of `cell/state.rs`, are the names at which an owner's admission judges an entry as one set aside, and no other name.

use std::cell::Cell;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use super::super::super::super::quiet::tests::{CALLS, DISABLED, Double, LEFT, ORDER, Scene};
use super::super::device::{initialized, pooled, unmarked};
use super::super::measure::{UNSTOPPED, Untenured, carried, judged_mark, marked};
use super::super::measure_steps_tests::{aside_of_another, freed, made_host};
use super::super::owner::{Refused, cpus_of};
use super::super::owner_tests::Scratch;
use super::super::said::{Deferred, waiting};
use super::super::state;
use super::proof::proved;
use super::{Check, Host, OwnerLock, Record, Recorded, quiet, spawn_quiet};
use crate::bind;
use crate::native::{EnvConfig, EnvError, PinError, PinStep, Unopened};
use crate::storage::CpuSet;

/// The line of a refused start under a mark of this boot, around what refused.
fn line(why: &str) -> String {
    format!(
        "a driver's stop was unproven in this boot, and no proof of a quiet controller lifts its mark: {why}: reboot the host before the next bind"
    )
}

/// The host fixture uses the same instance mark as `bind::mappings_tests::marked`.
const BOUND: &str = "4711\n";

const OTHER_INSTANCE: &str = "the function at the recorded address: the host shows another instance than the one the record's bind bound";

/// A place's host lists this guest IOMMU unit, so a start's posture is admitted with `early` set and clear.
const IOMMU_UNIT: &str = "class/iommu/dmar0";

/// One start's place: a state directory with its record, a host rooted in the scratch with every hugepage count at 0, and the directory of the address locks.
struct Place {
    _scratch: Scratch,
    state: PathBuf,
    host: Host,
    held: Recorded,
    boot: String,
    locks: PathBuf,
}

impl Place {
    fn new() -> Self {
        Self::of(Record(bind::mappings_tests::marked(Record::sample().0)))
    }

    fn unmarked() -> Self {
        Self::of(Record::sample())
    }

    fn of(mappings: Record) -> Self {
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        fs::create_dir(&state).unwrap();
        scratch.with_state(|dir| mappings.write(dir)).unwrap();
        let (instance, boot) = mappings.pair();
        let host = made_host(&scratch.path().join("now"), instance, boot);
        let (held, _) = mappings.standing(Check::Current).unwrap();
        let locks = host.0.under_root(Path::new(bind::DEVICE_LOCKS));
        let mut private = fs::DirBuilder::new();
        private.recursive(true).mode(0o700).create(&locks).unwrap();
        let function = host.0.pci(held.bdf());
        fs::create_dir_all(&function).unwrap();
        fs::write(function.join("vendor"), "0x1d0f\n").unwrap();
        fs::write(function.join("device"), "0x8061\n").unwrap();
        fs::write(function.join(bind::INSTANCE_MARK), BOUND).unwrap();
        fs::create_dir_all(host.sys().join(IOMMU_UNIT)).unwrap();
        Self {
            _scratch: scratch,
            state,
            host,
            held,
            boot: boot.to_owned(),
            locks,
        }
    }

    fn marker(&self) -> PathBuf {
        self.state.join(UNSTOPPED)
    }

    fn at(&self) -> At<'_> {
        (&self.held.0, self.held.1.marks.nvme)
    }

    /// The entry of the function at the recorded address that holds one half of its PCI pair.
    fn pair(&self, half: &str) -> PathBuf {
        self.host.0.pci(self.held.bdf()).join(half)
    }

    /// Plants the mark of this boot, as a killed owner leaves it.
    fn killed(&self) {
        fs::write(self.marker(), &self.boot).unwrap();
    }

    fn marked(&self) -> bool {
        left_at(&self.marker()).as_deref() == Some(self.boot.as_str())
    }

    /// The lock of the controller's address, as a bind and the driver's attach take it.
    fn address(&self) -> Result<bind::DeviceLock, String> {
        let taken = bind::DeviceLock::acquire(&self.locks, self.held.bdf());
        taken.map_err(|error| format!("{:?}", error.kind()))
    }

    /// A start over `double`, by [`Place::begin_by`] with the proof as its read of the mark.
    fn begin(&self, double: &Double, early: bool) -> (Result<(), Untenured>, u32, Option<usize>) {
        self.begin_by(double, early, proof)
    }

    /// A start over `double`: the start path's `unmarked` with `read` as its read of the mark, on the scripted clock, and an environment's start behind the hugepage counts as `early` has them read, which counts its calls and reads what the proof had done by then. It returns the start's result, the count of environments started, and the calls of the controller ahead of the first.
    fn begin_by(
        &self,
        double: &Double,
        early: bool,
        read: Read,
    ) -> (Result<(), Untenured>, u32, Option<usize>) {
        let (starts, ahead) = (Cell::new(0u32), Cell::new(None));
        let start = |nvme: &Recorded| {
            starts.set(starts.get() + 1);
            ahead.set(Some(double.log().len()));
            Ok(nvme.clone())
        };
        let read = |held: &Path, boot: &str| read(&self.host, double, self.at(), held, boot);
        let began = freed(|| {
            match unmarked(
                &self.host,
                (&self.state, &self.boot),
                &self.held,
                read,
                pooled(&self.host, early, start),
            ) {
                Err(refused) if refused.why() == "lock" => Err("the owner lock".to_owned()),
                began => Ok(began.map(drop)),
            }
        });
        (began.unwrap(), starts.get(), ahead.get())
    }
}

type At<'a> = (&'a bind::NvmeBinding, Option<bind::InstanceMark>);

/// A start's read of the mark over the scripted controller: the host, the controller, its record, the directory the owner lock holds, and the boot.
type Read = fn(&Host, &Double, At<'_>, &Path, &str) -> Result<(), String>;

/// The start's read: [`proved`] on the scripted clock.
fn proof(host: &Host, double: &Double, at: At<'_>, state: &Path, boot: &str) -> Result<(), String> {
    proved(
        host,
        double,
        at,
        |interval| double.paused(interval),
        state,
        boot,
    )
}

/// The planted read of the control: it removes the mark on its own word, with no call of the controller.
fn worded(_: &Host, _: &Double, _: At<'_>, state: &Path, _: &str) -> Result<(), String> {
    fs::remove_file(state.join(UNSTOPPED)).map_err(|error| error.to_string())
}

/// The start's read with a probe at each pause of the proof: a try of the lock of the controller's address, as a bind makes it. The read is refused where a try took the lock, which is free only where the proof walks outside it.
fn locked(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    let locks = host.0.under_root(Path::new(bind::DEVICE_LOCKS));
    let (tries, taken) = (Cell::new(0u32), Cell::new(0u32));
    let pause = |interval| {
        double.paused(interval);
        tries.set(tries.get() + 1);
        let took = bind::DeviceLock::acquire(&locks, &at.0.bdf).is_ok();
        taken.set(taken.get() + u32::from(took));
    };
    let proved = proved(host, double, at, pause, state, boot);
    match (tries.get(), taken.get()) {
        (3, 0) => proved,
        (tries, taken) => Err(format!(
            "{taken} of {tries} tries inside the proof took the address lock"
        )),
    }
}

/// The well-formed id of another boot than the sample record's.
const OTHER: &str = "6f2a9a1c-0000-4000-8000-000000000009";

/// The start's read over a mark that another writer changes inside the proof: each pause writes [`OTHER`] at the mark's name.
fn restamped(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    let pause = |interval| {
        double.paused(interval);
        fs::write(state.join(UNSTOPPED), OTHER).unwrap();
    };
    proved(host, double, at, pause, state, boot)
}

/// What a case changes of a killed owner's scene.
type Plant = fn(&mut Scene);

/// What a start under a killed owner's mark left over the scene that `plant` changes, with `read` as its read of the mark: the start's result, the count of environments started, and whether the mark stands with its bytes.
fn left_by(read: Read, plant: Plant) -> (Result<(), Untenured>, u32, bool) {
    let place = Place::new();
    place.killed();
    let mut scene = Scene::killed();
    plant(&mut scene);
    let double = Double::over(scene);
    let (began, starts, _) = place.begin_by(&double, true, read);
    (began, starts, place.marked())
}

/// The check of a refused start: the mark stands, no environment started, and the start ended as marked with the line of `why`.
fn kept((began, starts, marked): (Result<(), Untenured>, u32, bool), why: &str) {
    assert!(marked, "the mark was lifted behind {why}");
    assert_eq!(starts, 0, "an environment started behind {why}");
    assert_eq!(began, Err(Untenured::marked(line(why))));
}

/// The refusal at the command register: the device file's open left bus mastering set.
const MASTERING: &str = "step 4 (the command register): bus mastering reads set";

/// ADMITTED-BEHIND-THE-PROOF: under a killed owner's mark the start walks the proof's whole order, the proof's last step removes the mark, and only then the environment starts, once. A try of the lock of the controller's address at each of the proof's three pauses, between the disable's write and the certificate, is refused, and the lock is free again for the driver's attach behind the start.
#[test]
fn a_start_under_a_mark_of_this_boot_starts_its_environment_behind_the_proof_that_lifts_the_mark() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let (began, starts, ahead) = place.begin_by(&double, true, locked);
    let (log, writes) = (double.log(), double.writes());
    let address = freed(|| place.address()).map(drop);
    let marker = left_at(&place.marker()).is_some();
    drop((double, place));
    assert_eq!(began, Ok(()));
    assert_eq!(
        log,
        ORDER[..CALLS],
        "the proof's calls, in the table's order"
    );
    assert_eq!(writes, [DISABLED], "the one write");
    assert!(!marker, "the proof's last step removed the mark");
    let whole = Some(CALLS);
    assert_eq!(
        (starts, ahead),
        (1, whole),
        "one environment, behind every call"
    );
    assert_eq!(address, Ok(()), "the lock of the controller's address");
}

/// What a start left: its result, the controller's calls, what the mark's own name and a name aside hold, and the count of environments started.
type Left = (
    Result<(), Untenured>,
    Vec<&'static str>,
    [Option<String>; 2],
    u32,
);

/// What stands at `entry`, read by its name with no link followed: `None` where the name links nothing, and the bytes of a regular file. An entry of another type fails the case, and so does a read that fails for another cause than a name that links nothing.
fn left_at(entry: &Path) -> Option<String> {
    match fs::symlink_metadata(entry) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        read => {
            let kind = read.unwrap().file_type();
            assert!(kind.is_file(), "{}: {kind:?}", entry.display());
            Some(fs::read_to_string(entry).unwrap())
        }
    }
}

/// A start in a place whose state directory holds a mark of this boot at a name that a removal of another process set the mark aside to, and a mark of this boot at the mark's own name where `own` is set. It returns what the start left and what ASIDE-REFUSES holds that to: the refusal by the standing words behind the aside entry's path, under the directory's resolved path; no call of the controller; each entry with the bytes it held; and no environment.
fn beside_a_mark_aside(own: bool) -> [Left; 2] {
    let place = Place::new();
    let name = aside_of_another();
    fs::write(place.state.join(name), &place.boot).unwrap();
    if own {
        place.killed();
    }
    let double = Double::over(Scene::killed());
    let (began, starts, _) = place.begin(&double, true);
    let held = [place.marker(), place.state.join(name)].map(|entry| left_at(&entry));
    let entry = fs::canonicalize(&place.state).unwrap().join(name);
    let refused = format!(
        "{}: a driver's stop was unproven in this boot: reboot the host before the next bind",
        entry.display()
    );
    let kept = [own.then(|| place.boot.clone()), Some(place.boot.clone())];
    [
        (began, double.log(), held, starts),
        (Err(Untenured::marked(refused)), Vec::new(), kept, 0),
    ]
}

/// ASIDE-REFUSES, beside a mark of this boot at the mark's own name: the proof would lift that mark and the environment would start with the entry aside still standing, so the start is refused ahead of the proof. The mark at its own name stands with its bytes, as the entry aside does, and no environment starts.
#[test]
fn a_mark_of_this_boot_at_a_name_aside_keeps_the_proof_from_the_mark_at_its_own_name() {
    let _quiet = spawn_quiet();
    let [
        (began, calls, held, starts),
        (refused, none, kept, unstarted),
    ] = beside_a_mark_aside(true);
    assert_eq!(
        (held, starts),
        (kept, unstarted),
        "the two marks' bytes and the environments started"
    );
    assert_eq!(calls, none, "the controller's calls");
    assert_eq!(began, refused);
}

/// ASIDE-REFUSES, with no mark at the mark's own name: the proof's last step removes the mark at its own name alone, so a proof under a mark aside would call the controller for a removal that finds nothing. The start is refused ahead of the proof's first call, by the line that names the entry aside.
#[test]
fn a_mark_of_this_boot_at_a_name_aside_alone_refuses_the_start_with_no_call_of_the_controller() {
    let _quiet = spawn_quiet();
    let [
        (began, calls, held, starts),
        (refused, none, kept, unstarted),
    ] = beside_a_mark_aside(false);
    assert_eq!(calls, none, "the controller's calls");
    assert_eq!(
        (held, starts),
        (kept, unstarted),
        "the two marks' bytes and the environments started"
    );
    assert_eq!(began, refused);
}

/// ONE-FORM: each name of the table stands alone in a directory, over bytes that are no boot's id, which an admission turns down wherever it judges them. The admission's judgment turns the entry down as one at a name aside, in the name's listed spelling, for the names that the table marks and for no other; at the mark's own name it turns the entry down as that name's, inside no name aside; and at every other name it judges no entry and turns nothing down. The cell's `set_aside` over the stop mark's name answers as the table does. The table holds the name of a process of this number, the largest number a process can have, both ASCII cases, and the names that differ from the form by a number no process has, by its spelling, by a byte more or less, or by another record's name.
#[test]
fn the_cell_s_form_of_a_removal_name_of_the_stop_mark_is_the_admission_s() {
    let own = state::aside_name(UNSTOPPED);
    let names = [
        (aside_of_another(), true),
        (own.as_str(), true),
        ("cell-unstopped.1.aside", true),
        ("CELL-UNSTOPPED.41.ASIDE", true),
        ("Cell-Unstopped.4294967295.aSiDe", true),
        ("cell-unstopped", false),
        ("cell-unstopped.0.aside", false),
        ("cell-unstopped.041.aside", false),
        ("cell-unstopped.+41.aside", false),
        ("cell-unstopped.4294967296.aside", false),
        ("cell-unstopped.aside", false),
        ("cell-unstopped..aside", false),
        ("cell-unstopped.41.aside.tmp", false),
        ("cell-unstopped.41.asides", false),
        ("cell-unstopped41.aside", false),
        ("xcell-unstopped.41.aside", false),
        ("cell-un\u{17f}topped.41.aside", false),
        ("cell-open.3.41.aside", false),
        ("cell-identity.41.aside", false),
    ];
    for (name, aside) in names {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join(name), "no boot's id").unwrap();
        let held = bind::HeldDirectory::open(&dir).unwrap();
        let judged = bind::judged_marks(&held, Some(OTHER)).map(drop);
        let answered = match (&judged, aside, name == UNSTOPPED) {
            (Err(bind::BootMarkRefusal::Aside(listed, refusal)), true, _) => {
                let unformed = matches!(**refusal, bind::BootMarkRefusal::Malformed);
                listed.as_os_str() == name && unformed
            }
            (Err(bind::BootMarkRefusal::Malformed), false, true) | (Ok(()), false, false) => true,
            _ => false,
        };
        assert!(answered, "the admission at {name}: {judged:?}");
        let read = state::set_aside(name.as_bytes(), UNSTOPPED);
        assert_eq!(read, aside, "the cell's form at {name}");
    }
}

/// The start's read with the next mount comparison of an entry failed once: the read of the first entry that the admission's judgment opens fails, and every read behind it answers.
fn unread_once(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    bind::UNREAD.set(Some(libc::EIO));
    let read = proof(host, double, at, state, boot);
    match bind::UNREAD.take() {
        None => read,
        Some(_) => Err("no read of an entry took the scripted failure".to_owned()),
    }
}

/// A start in a place whose state directory holds a mark of an earlier boot at a name aside, which the admission passes wherever it reads it, and a mark of this boot at the mark's own name where `own` is set, with the first read of an entry failed once. It returns what the start left and what ONE-PASS holds that to: the refusal by the line of the read that failed, which names the entry aside by its path; no call of the controller; each entry with the bytes it held; and no environment.
fn beside_a_read_that_fails_once(own: bool) -> [Left; 2] {
    let place = Place::new();
    let name = aside_of_another();
    fs::write(place.state.join(name), OTHER).unwrap();
    if own {
        place.killed();
    }
    let double = Double::over(Scene::killed());
    let (began, starts, _) = place.begin_by(&double, true, unread_once);
    let held = [place.marker(), place.state.join(name)].map(|entry| left_at(&entry));
    let entry = fs::canonicalize(&place.state).unwrap().join(name);
    let unread = std::io::Error::from_raw_os_error(libc::EIO);
    let refused = format!(
        "{}: read: the mount of the file {name} or of its directory could not be read: {unread}",
        entry.display()
    );
    let kept = [own.then(|| place.boot.clone()), Some(OTHER.to_owned())];
    [
        (began, double.log(), held, starts),
        (Err(Untenured::marked(refused)), Vec::new(), kept, 0),
    ]
}

/// ONE-PASS, with no mark at the mark's own name: a judgment that failed at an entry aside shows no directory free of a mark, so the start is refused by that failure and starts no environment, though a second judgment of the same directory would pass the entry as a mark of an earlier boot.
#[test]
fn a_read_of_an_entry_aside_that_fails_once_refuses_the_start_and_starts_no_environment() {
    let _quiet = spawn_quiet();
    let [
        (began, calls, held, starts),
        (refused, none, kept, unstarted),
    ] = beside_a_read_that_fails_once(false);
    assert_eq!(starts, unstarted, "the environments started");
    assert_eq!(began, refused);
    assert_eq!((calls, held), (none, kept));
}

/// ONE-PASS, beside a mark of this boot at the mark's own name: the judgment that failed at the entry aside is the start's answer, in the failed read's own words. The start is not refused by the standing words of a mark of this boot, which a second judgment of the directory would give, and no proof is made: the controller is not called and both entries keep their bytes.
#[test]
fn a_read_of_an_entry_aside_that_fails_once_is_not_worded_as_the_mark_of_this_boot_beside_it() {
    let _quiet = spawn_quiet();
    let [
        (began, calls, held, starts),
        (refused, none, kept, unstarted),
    ] = beside_a_read_that_fails_once(true);
    assert_eq!(began, refused);
    assert_eq!((calls, held, starts), (none, kept, unstarted));
}

/// What a row of ONE-PASS plants at a name aside: a mark of this boot, other bytes, or a directory.
enum Aside {
    ThisBoot,
    Bytes(&'static str),
    Directory,
}

/// ONE-PASS, for each reading of a name aside that the pass does not answer with a mark of this boot at the mark's own name. Bytes that are no boot's id and an entry that is no regular file refuse the start by the entry's own line. A mark of this boot aside refuses it by the standing words behind the entry's path, beside a mark of an earlier boot at the mark's own name. A mark of an earlier boot aside refuses nothing, so the environment starts, once. In none of the four is the controller called, and each entry stands as it stood.
#[test]
fn a_start_takes_the_one_pass_s_answer_for_each_entry_at_a_name_aside_and_makes_no_proof() {
    let _quiet = spawn_quiet();
    let rows = [
        (
            None,
            Aside::Bytes("no boot's id"),
            Some(" holds no boot's id; reboot the host before the next start and remove the file"),
        ),
        (None, Aside::Directory, Some(": read: ")),
        (
            Some(OTHER),
            Aside::ThisBoot,
            Some(
                ": a driver's stop was unproven in this boot: reboot the host before the next bind",
            ),
        ),
        (None, Aside::Bytes(OTHER), None),
    ];
    for (own, aside, refused) in rows {
        let place = Place::new();
        let entry = place.state.join(aside_of_another());
        match &aside {
            Aside::ThisBoot => fs::write(&entry, &place.boot).unwrap(),
            Aside::Bytes(held) => fs::write(&entry, held).unwrap(),
            Aside::Directory => fs::create_dir(&entry).unwrap(),
        }
        if let Some(own) = own {
            fs::write(place.marker(), own).unwrap();
        }
        let double = Double::over(Scene::killed());
        let (began, starts, _) = place.begin(&double, true);
        let named = fs::canonicalize(&place.state)
            .unwrap()
            .join(aside_of_another());
        let environments = match (refused, &began) {
            (None, Ok(())) => 1,
            (Some(behind), Err(refusal)) => {
                let opens = format!("{}{behind}", named.display());
                assert!(refusal.is_marked(), "{refusal:?}");
                assert!(refusal.why().starts_with(&opens), "{refusal:?}");
                0
            }
            (refused, began) => panic!("the start ended {began:?} where {refused:?} stands"),
        };
        assert_eq!((double.log(), starts), (Vec::new(), environments));
        assert_eq!(
            left_at(&place.marker()).as_deref(),
            own,
            "the mark's own name"
        );
        match aside {
            Aside::ThisBoot => assert_eq!(left_at(&entry), Some(place.boot.clone())),
            Aside::Bytes(held) => assert_eq!(left_at(&entry).as_deref(), Some(held)),
            Aside::Directory => {
                let kind = fs::symlink_metadata(&entry).unwrap().file_type();
                assert!(kind.is_dir(), "{kind:?}");
            }
        }
    }
}

/// The start's read with the entry at the mark's own name changed between the check's two reads of that name: `left` is what the name holds from then on, and `None` unlinks it. The check's own read comes first. The admission then judges each entry at a name aside ahead of the mark's own name, and its pin of the first of them is the next pin on this thread: the change runs behind that pin, ahead of the admission's read of the mark's own name. A case plants a mark of an earlier boot at a name aside for it, which the admission passes.
fn between_the_reads(
    left: Option<String>,
    (host, double, at): (&Host, &Double, At<'_>),
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    changing(state, left);
    let read = proof(host, double, at, state, boot);
    match bind::PINNED.take() {
        None => read,
        Some(_) => Err("no pin took the scripted change".to_owned()),
    }
}

/// Stores the change of [`between_the_reads`] for the next pin on this thread.
fn changing(state: &Path, left: Option<String>) {
    let mark = state.join(UNSTOPPED);
    let change = move || match left {
        None => fs::remove_file(mark).unwrap(),
        Some(held) => fs::write(mark, held).unwrap(),
    };
    bind::PINNED.set(Some(Box::new(change)));
}

/// The start's read over an entry at the mark's own name that is unlinked between the check's two reads.
fn gone_between(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    between_the_reads(None, (host, double, at), state, boot)
}

/// The start's read over an entry at the mark's own name that holds an earlier boot's id from between the check's two reads on.
fn stale_between(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    between_the_reads(Some(OTHER.to_owned()), (host, double, at), state, boot)
}

/// The start's read over an entry at the mark's own name that holds no boot's id from between the check's two reads on.
fn unformed_between(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    let unformed = Some("no boot's id".to_owned());
    between_the_reads(unformed, (host, double, at), state, boot)
}

/// The start's read over a mark's own name that holds this boot's id from between the check's two reads on.
fn current_between(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    between_the_reads(Some(boot.to_owned()), (host, double, at), state, boot)
}

/// The refusal of a pass whose own read found a mark of this boot at the mark's own name and whose admission then turned nothing down.
const WENT: &str = "cell-unstopped: this check read a mark of this boot at the name, and the admission's read of the name behind it turned nothing down: the two reads disagree, so the pass judged no one state of the entry and entitles to no proof of a quiet controller";

/// The refusal of a pass whose own read found no mark of this boot at the mark's own name and whose admission then found one.
const CAME: &str = "cell-unstopped: this check read no mark of this boot at the name, and the admission's read of the name behind it found one: the two reads disagree, so the pass judged no one state of the entry and entitles to no proof of a quiet controller";

/// TWO-READS: the proof is made only where both reads of the mark's own name found a mark of this boot. Each row changes the entry at that name between the check's own read and the admission's. A mark of this boot that is gone by then, or holds an earlier boot's id by then, is turned down by no refusal of the admission; a name that held nothing, or an earlier boot's mark, and holds this boot's id by then is turned down by the admission alone. Each of the four is refused by the line that says which way the two reads disagree, the controller is not called and no environment starts. Where a mark of this boot holds no boot's id by then, the admission's own refusal of it is the start's answer, again with no call. A start's read ahead of its owner, over a disagreement of either direction, carries nothing to the owner's read: it is refused by the same line. Each place holds a mark of an earlier boot at a name aside, which the admission passes and which stays: the admission's pin of that entry is where the change runs.
#[test]
fn a_start_whose_two_reads_of_the_mark_s_own_name_disagree_makes_no_proof() {
    let _quiet = spawn_quiet();
    let unformed = "cell-unstopped holds no boot's id; reboot the host before the next start and remove the file";
    type Row = (
        Option<&'static str>,
        Read,
        Option<&'static str>,
        &'static str,
    );
    const THIS: &str = "this boot";
    let rows: [Row; 5] = [
        (Some(THIS), gone_between, None, WENT),
        (Some(THIS), stale_between, Some(OTHER), WENT),
        (Some(THIS), unformed_between, Some("no boot's id"), unformed),
        (None, current_between, Some(THIS), CAME),
        (Some(OTHER), current_between, Some(THIS), CAME),
    ];
    let mut seen = Vec::new();
    let mut wanted = Vec::new();
    for (first, read, left, refused) in rows {
        let place = Place::new();
        let held = |held: &'static str| match held {
            THIS => place.boot.clone(),
            other => other.to_owned(),
        };
        if let Some(first) = first {
            fs::write(place.marker(), held(first)).unwrap();
        }
        let aside = place.state.join(aside_of_another());
        fs::write(&aside, OTHER).unwrap();
        let double = Double::over(Scene::killed());
        let (began, starts, _) = place.begin_by(&double, true, read);
        let stand = [left_at(&place.marker()), left_at(&aside)];
        seen.push((double.log(), starts, began, stand));
        let refused = Err(Untenured::marked(refused.to_owned()));
        let kept = [left.map(held), Some(OTHER.to_owned())];
        wanted.push((Vec::new(), 0, refused, kept));
    }
    assert_eq!(
        seen, wanted,
        "each row's calls of the controller, environments started, refusal and entries"
    );
    for (first, left, refused) in [(true, None, WENT), (false, Some(THIS), CAME)] {
        let place = Place::new();
        if first {
            place.killed();
        }
        let aside = place.state.join(aside_of_another());
        fs::write(&aside, OTHER).unwrap();
        let left = left.map(|_| place.boot.clone());
        changing(&place.state, left.clone());
        let started = carried(&place.state, &place.boot);
        assert!(bind::PINNED.take().is_none(), "no pin took the change");
        assert_eq!(started, Err(refused.to_owned()));
        assert_eq!(left_at(&place.marker()), left);
        assert_eq!(left_at(&aside).as_deref(), Some(OTHER));
    }
}

/// The stale mark that a pass reports is its own read's, the first of the two, as it was before the check asked the admission: a name that held nothing at that read and holds an earlier boot's mark at the admission's is reported as no stale mark, and a name that held an earlier boot's mark and holds nothing by then as a stale one. Neither is a disagreement on a mark of this boot, so neither refuses. What a pass reports stale is removed only by a removal that reads the entry again.
#[test]
fn the_stale_mark_that_a_pass_reports_is_its_own_read_s() {
    for (first, left, stale) in [(None, Some(OTHER), false), (Some(OTHER), None, true)] {
        let place = Place::new();
        if let Some(first) = first {
            fs::write(place.marker(), first).unwrap();
        }
        let aside = place.state.join(aside_of_another());
        fs::write(&aside, OTHER).unwrap();
        changing(&place.state, left.map(str::to_owned));
        let read = judged_mark(&place.state, &place.boot);
        assert!(bind::PINNED.take().is_none(), "no pin took the change");
        assert_eq!(read, Ok(stale));
        assert_eq!(left_at(&place.marker()).as_deref(), left);
    }
}

/// REFUSED-WITH-THE-MARK: a start whose proof is refused, at the command register, at the disable's wait or at the device file, ends as marked with the proof's line, the mark stands with its bytes, and no environment starts.
#[test]
fn a_start_whose_proof_is_refused_keeps_the_mark_and_starts_no_environment() {
    let _quiet = spawn_quiet();
    let plants: [(Plant, &str); 3] = [
        (|scene| scene.behind_open = LEFT, MASTERING),
        (
            |scene| scene.drops_ready = None,
            "step 6 (the controller's disable): ready stayed set through 1000 reads of the status",
        ),
        (
            |scene| scene.unopened = Some(|| Unopened::Busy),
            "step 3 (the function's device file): the group has another holder",
        ),
    ];
    for (plant, why) in plants {
        kept(left_by(proof, plant), why);
    }
}

/// The control of the refusal cases: a read of the mark that removes it on its own word, with no proof, starts an environment over a controller whose bus mastering reads set, and the check of that refusal fails at its first assertion.
#[test]
#[should_panic(
    expected = "the mark was lifted behind step 4 (the command register): bus mastering reads set"
)]
fn negative_control_a_read_that_lifts_the_mark_on_a_word_fails_the_check_of_a_refused_start() {
    let quiet = spawn_quiet();
    let left = left_by(worded, |scene| scene.behind_open = LEFT);
    drop(quiet);
    kept(left, MASTERING);
}

/// REFUSED-WITH-THE-MARK, at the proof's last step: the removal goes by the mark's bytes. Where the entry holds another boot's id by the proof's end, the removal takes nothing, the start is refused at step 9 behind every call of the controller, the entry stands with the bytes it then held, and no environment starts.
#[test]
fn a_mark_that_holds_other_bytes_at_the_proof_s_end_stands_and_refuses_the_start_at_the_removal() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let (began, starts, _) = place.begin_by(&double, true, restamped);
    let (calls, held) = (
        double.log().len(),
        left_at(&place.marker()).map(String::into_bytes),
    );
    drop((double, place));
    let why = "step 9 (the mark's removal): cell-unstopped no longer holds this boot's id";
    assert_eq!(began, Err(Untenured::marked(line(why))));
    assert_eq!(
        (calls, starts),
        (CALLS, 0),
        "behind every call, with no environment"
    );
    assert_eq!(held, Some(OTHER.as_bytes().to_vec()), "the entry's bytes");
}

/// COMPETING-LOCK: a second incarnation holds the owner lock, so the start is refused at the lock with the mark unread; a bind holds the lock of the controller's address, so the proof is refused ahead of its first call of the controller. Each leaves the mark and starts no environment, and the same start is admitted once the bind's lock is given back.
#[test]
fn a_second_incarnation_and_a_bind_each_keep_the_proof_from_the_controller() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let unreached = |_: &Path, _: &str| -> Result<(), String> { panic!("the mark was read") };
    let unstarted = |_: &Recorded| -> Result<(), Refused> { panic!("an environment started") };
    let other = freed(|| OwnerLock::acquire(&place.state).map_err(|_| "the owner lock".to_owned()));
    let other = other.unwrap();
    let second = unmarked(
        &place.host,
        (&place.state, &place.boot),
        &place.held,
        unreached,
        unstarted,
    );
    drop(other);
    let bind = freed(|| place.address()).unwrap();
    let (held, starts, _) = place.begin(&double, true);
    let surplus = "kernel/mm/hugepages/hugepages-2048kB/surplus_hugepages";
    let surplus = place.host.sys().join(surplus);
    fs::write(&surplus, "1\n").unwrap();
    let (counted, _, _) = place.begin(&double, true);
    fs::write(&surplus, "0\n").unwrap();
    let (calls, marked) = (double.log().len(), place.marked());
    drop(bind);
    let (behind, started, _) = place.begin(&double, true);
    let lifted = !left_at(&place.marker()).is_some();
    drop((double, place));
    assert_eq!(second.map(drop), Err(Untenured::refused("lock".to_owned())));
    let why = "the lock of the controller's address: WouldBlock";
    assert_eq!(held, Err(Untenured::marked(line(why))));
    let ahead = Err(Untenured::marked(line(why)));
    assert_eq!(
        counted, ahead,
        "the lock is taken ahead of the counts' read"
    );
    assert_eq!(
        (calls, starts, marked),
        (0, 0, true),
        "under the bind's lock"
    );
    assert_eq!((behind, started, lifted), (Ok(()), 1, true), "behind it");
}

/// IDENTITY: under a mark of this boot the proof touches only the function its record names. A function at the recorded address whose PCI pair is another, and one whose pair cannot be read, are refused under the address lock ahead of any call of the controller, by a line that names the pair read; the mark stands with its bytes and no environment starts. With the recorded pair back the same start is admitted.
#[test]
fn a_function_of_another_pair_at_the_recorded_address_is_refused_ahead_of_any_call_of_it() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let device = place.pair("device");
    fs::write(&device, "0x8062\n").unwrap();
    let other = place.begin(&double, true);
    fs::remove_file(&device).unwrap();
    let unread = place.begin(&double, true);
    let left = (double.log().len(), place.marked());
    fs::write(&device, "0x8061\n").unwrap();
    let recorded = place.begin(&double, true);
    drop((double, place));
    let other_pair = "the function at the recorded address: its PCI pair reads 1d0f:8062, and the record holds 1d0f:8061";
    let no_pair = "the function at the recorded address: its PCI pair cannot be read, and the record holds 1d0f:8061";
    let refused = |why: &str| (Err(Untenured::marked(line(why))), 0, None);
    assert_eq!(other, refused(other_pair));
    assert_eq!(unread, refused(no_pair));
    assert_eq!(left, (0, true), "the controller's calls and the mark");
    assert_eq!(recorded, (Ok(()), 1, Some(CALLS)), "the recorded pair");
}

/// INSTANCE: The PCI pair identifies the model. The instance mark distinguishes a replacement volume of that model at the recorded address.
#[test]
fn another_instance_of_the_recorded_model_at_the_address_is_refused_by_name_before_any_register() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    let double = Double::over(Scene::killed());
    let shown = place.host.0.pci(place.held.bdf()).join(bind::INSTANCE_MARK);
    fs::write(&shown, "4712\n").unwrap();
    let unmarked = place.begin(&double, true);
    place.killed();
    let marked = place.begin(&double, true);
    let left = (double.log().len(), double.writes().len(), place.marked());
    fs::write(&shown, BOUND).unwrap();
    let same = place.begin(&double, true);
    let lifted = !left_at(&place.marker()).is_some();
    drop((double, place));
    let refused = Err(Untenured::refused(OTHER_INSTANCE.to_owned()));
    assert_eq!(unmarked, (refused, 0, None), "with no mark of this boot");
    let kept = Err(Untenured::marked(line(OTHER_INSTANCE)));
    assert_eq!(marked, (kept, 0, None), "under a mark of this boot");
    assert_eq!(left, (0, 0, true), "the calls, the writes and the mark");
    assert_eq!(same, (Ok(()), 1, Some(CALLS)), "the recorded instance");
    assert!(
        lifted,
        "the proof over the recorded instance lifted the mark"
    );
}

#[test]
fn a_record_with_no_instance_mark_starts_by_its_pair_and_is_refused_under_a_mark_of_this_boot() {
    let _quiet = spawn_quiet();
    let place = Place::unmarked();
    let double = Double::over(Scene::killed());
    let by_pair = place.begin(&double, true);
    let device = place.pair("device");
    fs::write(&device, "0x8062\n").unwrap();
    let other = place.begin(&double, true);
    fs::write(&device, "0x8061\n").unwrap();
    place.killed();
    let marked = place.begin(&double, true);
    let left = (double.log().len(), place.marked());
    drop((double, place));
    assert_eq!(by_pair, (Ok(()), 1, Some(0)), "with no mark of this boot");
    let pair = "the function at the recorded address: its PCI pair reads 1d0f:8062, and the record holds 1d0f:8061";
    let refused = Err(Untenured::refused(pair.to_owned()));
    assert_eq!(other, (refused, 0, None), "another pair");
    let why = "the mapped device entry carries no mark of the instance its bind bound";
    let kept = Err(Untenured::marked(line(why)));
    assert_eq!(marked, (kept, 0, None), "under a mark of this boot");
    assert_eq!(left, (0, true), "the controller's calls and the mark");
}

/// HUGEPAGE-COUNTS: the counts refuse at both of their reads. With the host's overcommit setting, a size's overcommit count or a size's surplus count above 0, or a count that reads as no number: a start with no mark is refused ahead of its environment on a host with no IOMMU, by the count's line and with no mark written, and starts its environment where an IOMMU stands; and a start under a mark of this boot is refused ahead of the proof's first call of the controller, with the mark kept and no environment. With every count at 0 both starts are admitted.
#[test]
fn a_hugepage_count_above_0_refuses_the_environment_on_a_host_with_no_iommu_and_refuses_the_proof()
{
    let _quiet = spawn_quiet();
    let place = Place::new();
    let size = "kernel/mm/hugepages/hugepages-2048kB";
    let setting = place.host.proc().join("sys/vm/nr_overcommit_hugepages");
    let overcommit = place.host.sys().join(size).join("nr_overcommit_hugepages");
    let surplus = place.host.sys().join(size).join("surplus_hugepages");
    let larger = place
        .host
        .sys()
        .join("kernel/mm/hugepages/hugepages-1048576kB");
    fs::create_dir(&larger).unwrap();
    fs::write(larger.join("nr_overcommit_hugepages"), "0\n").unwrap();
    let larger_surplus = larger.join("surplus_hugepages");
    fs::write(&larger_surplus, "0\n").unwrap();
    let rows = [
        (
            &setting,
            "2\n",
            "hugepages: sys/vm/nr_overcommit_hugepages reads 2, above 0",
        ),
        (
            &overcommit,
            "3\n",
            "hugepages: hugepages-2048kB/nr_overcommit_hugepages reads 3, above 0",
        ),
        (
            &surplus,
            "1\n",
            "hugepages: hugepages-2048kB/surplus_hugepages reads 1, above 0",
        ),
        (
            &larger_surplus,
            "1\n",
            "hugepages: hugepages-1048576kB/surplus_hugepages reads 1, above 0",
        ),
        (
            &surplus,
            "many\n",
            "hugepages: hugepages-2048kB/surplus_hugepages cannot be read as a count",
        ),
    ];
    let mut seen = Vec::new();
    for (count, text, why) in rows {
        fs::write(count, text).unwrap();
        let double = Double::over(Scene::killed());
        let early = place.begin(&double, true);
        let clear = !left_at(&place.marker()).is_some();
        let late = place.begin(&double, false);
        place.killed();
        let proof = place.begin(&double, true);
        let left = (double.log().len(), place.marked());
        seen.push((why, early, clear, late, proof, left));
        fs::remove_file(place.marker()).unwrap();
        fs::write(count, "0\n").unwrap();
    }
    let double = Double::over(Scene::killed());
    let clean = place.begin(&double, true);
    place.killed();
    let behind = place.begin(&double, true);
    fs::remove_dir_all(&larger).unwrap();
    fs::remove_dir_all(place.host.sys().join(size)).unwrap();
    let unlisted = place.begin(&double, true);
    drop((double, place));
    for (why, early, clear, late, proof, left) in seen {
        let refused = Err(Untenured::refused(why.to_owned()));
        assert_eq!(early, (refused, 0, None), "with no IOMMU");
        assert!(clear, "a mark behind {why}");
        assert_eq!(late, (Ok(()), 1, Some(0)), "with an IOMMU: {why}");
        let marked = Err(Untenured::marked(line(why)));
        assert_eq!(proof, (marked, 0, None), "the proof");
        assert_eq!(left, (0, true), "the controller and the mark behind {why}");
    }
    assert_eq!(clean, (Ok(()), 1, Some(0)), "with every count at 0");
    assert_eq!(behind, (Ok(()), 1, Some(CALLS)), "and behind the proof");
    let none = "hugepages: kernel/mm/hugepages lists no size".to_owned();
    assert_eq!(unlisted, (Err(Untenured::refused(none)), 0, None));
}

#[test]
fn a_start_with_no_iommu_is_refused_ahead_of_its_environment_where_the_kernel_can_move_a_huge_page()
{
    const HEAD: &str = "registration: Frames: no IOMMU pins a huge page here, and the kernel may move one that a device addresses: ";
    const AREA: &str = "CmaTotal: 65536 kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host";
    const SWITCH: &str = "vm.enable_soft_offline = 1: set vm.enable_soft_offline=0";
    const NO_IOMMU: &str = "registration: Mode: DmaObserved { guest_iommu: Some(false), vfio_no_iommu: Some(true), movable: None }";
    let _quiet = spawn_quiet();
    let place = Place::new();
    let table = "/dev/root / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    place.host.mounts(table);
    let (proc, sys) = (place.host.proc(), place.host.sys());
    let unit = sys.join(IOMMU_UNIT);
    fs::remove_dir(&unit).unwrap();
    let mode = sys.join("module/vfio/parameters");
    fs::create_dir_all(&mode).unwrap();
    let mode = mode.join("enable_unsafe_noiommu_mode");
    fs::write(&mode, "Y\n").unwrap();
    fs::write(proc.join("sys/vm/memory_failure_recovery"), "1\n").unwrap();
    let set = |area: &str, switch: &str| {
        let meminfo = format!(
            "MemTotal:       259244576 kB\nCmaTotal: {area} kB\nCmaFree:               0 kB\nHugepagesize:       2048 kB\n"
        );
        fs::write(proc.join("meminfo"), meminfo).unwrap();
        fs::write(proc.join("sys/vm/enable_soft_offline"), switch).unwrap();
    };
    let rows = [
        ("65536", "0\n", format!("{HEAD}{AREA}")),
        ("0", "1\n", format!("{HEAD}{SWITCH}")),
        ("65536", "1\n", format!("{HEAD}{AREA}; and {SWITCH}")),
    ];
    let double = Double::over(Scene::killed());
    let mut seen = Vec::new();
    for (area, switch, why) in rows {
        set(area, switch);
        let early = place.begin(&double, true);
        let late = place.begin(&double, false);
        seen.push((why, early, late, !left_at(&place.marker()).is_some()));
    }
    fs::create_dir_all(&unit).unwrap();
    fs::write(&mode, "N\n").unwrap();
    let pinned = [true, false].map(|early| place.begin(&double, early));
    fs::remove_dir(&unit).unwrap();
    fs::write(&mode, "Y\n").unwrap();
    set("0", "0\n");
    let closed = place.begin(&double, true);
    let forbidden = place.begin(&double, false);
    drop((double, place));
    let posture = || (Err(Untenured::refused(NO_IOMMU.to_owned())), 0, None);
    for (why, early, late, clear) in seen {
        let refused = Err(Untenured::refused(why.clone()));
        assert_eq!(early, (refused, 0, None), "with no IOMMU and `early` set");
        assert_eq!(late, posture(), "`early` clear: {why}");
        assert!(clear, "a mark behind {why}");
    }
    let started = || (Ok(()), 1, Some(0));
    assert_eq!(pinned, [started(), started()], "under a guest IOMMU");
    assert_eq!(closed, started(), "both roads closed with no IOMMU");
    assert_eq!(forbidden, posture(), "both roads closed, `early` clear");
}

/// STANDING-READS: the read of the mark ahead of an environment is the standing read for every mark but this boot's. No mark and another boot's mark pass and leave the mark as it stood, and a malformed mark, or a mark that equals a malformed boot id, refuses with its standing line and stands, each with no call of the controller. A mark of this boot goes to the proof, and the start's own read, [`quiet`], makes it over the host's own function, which the rooted host does not have: the proof is refused at its first step and the mark stands.
#[test]
fn the_start_s_read_of_the_mark_takes_the_proof_for_a_mark_of_this_boot_alone() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    let double = Double::over(Scene::killed());
    let read = || {
        let pause = |interval| double.paused(interval);
        let at = place.at();
        proved(&place.host, &double, at, pause, &place.state, &place.boot)
    };
    let none = (read(), left_at(&place.marker()).is_some());
    fs::write(place.marker(), OTHER).unwrap();
    let stale = (read(), left_at(&place.marker()).map(String::into_bytes));
    let unformed = "a mark of no boot";
    fs::write(place.marker(), unformed).unwrap();
    let malformed = (read(), left_at(&place.marker()).map(String::into_bytes));
    let pause = |interval| double.paused(interval);
    let at = place.at();
    let same = proved(&place.host, &double, at, pause, &place.state, unformed);
    let same = (same, left_at(&place.marker()).map(String::into_bytes));
    let calls = double.log().len();
    place.killed();
    let own = quiet(&place.host, &place.held, &place.state, &place.boot);
    let this_boot = (own.unwrap_err(), place.marked());
    drop((double, place));
    assert_eq!(none, (Ok(()), false));
    assert_eq!(stale, (Ok(()), Some(OTHER.as_bytes().to_vec())));
    let standing = "cell-unstopped holds no boot's id: reboot the host before the next bind and remove the file";
    let stands = Some(unformed.as_bytes().to_vec());
    assert_eq!(malformed, (Err(standing.to_owned()), stands.clone()));
    let unproven =
        "a driver's stop was unproven in this boot: reboot the host before the next bind";
    let refused = (Err(unproven.to_owned()), stands);
    assert_eq!(same, refused, "a malformed boot id");
    assert_eq!(
        calls, 0,
        "calls of the controller with no mark of this boot"
    );
    let (refused, marked) = this_boot;
    let step = line("step 1 (the function's open by its config)");
    let step = step.split_once(": reboot").map(|(head, _)| head).unwrap();
    assert!(refused.starts_with(step), "{refused}");
    assert!(
        refused.ends_with(": reboot the host before the next bind"),
        "{refused}"
    );
    assert!(
        marked,
        "the mark of this boot stands behind the refused proof"
    );
}

/// NAMED-CAUSE, for the page pin's refusal of a native install that holds no page: the expected words are what the pin's own error prints behind its last colon. The start ends under the code alone, so its line is the one place that states the cause to a reader of the error stream.
#[test]
fn a_start_whose_environment_the_page_pin_refuses_names_the_pin_s_cause() {
    let _quiet = spawn_quiet();
    let place = Place::unmarked();
    let pin = PinError {
        step: PinStep::Library,
        code: libc::ENOSYS,
    };
    let printed = pin.to_string();
    let (_, cause) = printed.rsplit_once(": ").unwrap();
    let start = || {
        let cpus = cpus_of(Ok(CpuSet::from_cpus(&[5]).unwrap()), Ok(9)).unwrap();
        let refusing = move |_: &EnvConfig<'_>| Err::<(), _>(EnvError::Pin(pin));
        initialized(Some(cpus), refusing)
    };

    let refused = start()(&place.held).unwrap_err();
    assert_eq!(refused.code, "environment");
    let reason = refused.reason.unwrap_or_default();
    assert!(reason.contains(cause), "{reason:?} names no {cause:?}");

    let at = (place.state.as_path(), place.boot.as_str());
    let (ended, lines) = freed(|| {
        let _said = Deferred::begin();
        match unmarked(&place.host, at, &place.held, marked, start()) {
            Err(refused) if refused.why() == "lock" => Err("the owner lock".to_owned()),
            ended => Ok((ended.map(drop), waiting())),
        }
    })
    .unwrap();
    assert_eq!(ended, Err(Untenured::refused("environment".to_owned())));
    let [line] = lines.as_slice() else {
        panic!("the start's one line: {lines:?}");
    };
    assert!(line.starts_with("measure: environment: "), "{line}");
    assert!(line.contains(cause), "{line}");
}

/// Nothing but the proof's certificate reaches the removal of a mark of this boot: the removal takes a `Certificate` by value, its one caller is the proof's last step, and the volume's read of the mark ahead of an environment is [`quiet`]. The texts are the source of `proof.rs` and of `device.rs`; the other kinds' read is held by their own case of a start under a mark of this boot.
#[test]
fn the_removal_of_a_mark_of_this_boot_takes_the_certificate_by_value_from_the_proof_alone() {
    let source = include_str!("proof.rs");
    let removal = "\nfn lifted(state: &Path, boot: &str, proof: Certificate) -> io::Result<()> {\n";
    assert_eq!(
        source.matches(removal).count(),
        1,
        "the removal's signature"
    );
    assert_eq!(
        source.matches("lifted(").count(),
        2,
        "its definition and one call"
    );
    let call = "admitted(controller, pause, |proof| lifted(state, boot, proof))";
    assert_eq!(source.matches(call).count(), 1, "the proof's last step");
    let device = include_str!("../device.rs");
    let first = "|held, boot| quiet(&Host::system(), binding, held, boot),";
    assert_eq!(device.matches(first).count(), 1, "the volume's read");
}
