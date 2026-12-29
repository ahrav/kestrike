//! The cell's start under a stop mark of this boot: the proof of a quiet controller ahead of the environment, the mark's lift by that proof alone, the host's hugepage counts, and a reuse's look-up for a live node.
//!
//! The cases run the start path's own function, `unmarked`, with the read a start makes of the mark, [`proved`], over the scripted controller of the proof's own cases, and with the environment's start behind [`pooled`], on a host rooted in a scratch directory; six cases of the hugepage counts call their read, `hugepages_pooled`, by itself, and one case runs a reuse's probe under a cover of the descriptors' directory. They hold seven obligations:
//!
//! - ADMITTED-BEHIND-THE-PROOF: a start under a mark of this boot starts its environment only behind the proof's whole order, with the mark removed by the proof's last step and the lock of the controller's address given back.
//! - REFUSED-WITH-THE-MARK: each refusal, of a step of the proof, of a competing lock or of a hugepage count, leaves the mark with its bytes and starts no environment, in a line that names what refused and ends with the standing words on the reboot.
//! - COMPETING-LOCK: a second incarnation, which holds the owner lock, and a bind, which holds the lock of the controller's address, each keep the proof from its first call of the controller.
//! - IDENTITY: a function at the recorded address whose PCI pair is not the record's, or cannot be read, is refused ahead of any call of it, with the mark kept.
//! - HUGEPAGE-COUNTS: a count of hugepages outside a reserved pool that reads above 0, or reads as no count, refuses the proof, and refuses the environment of a start on a host with no IOMMU, which writes no mark. The sizes and their counts are those of the directory of sizes that was judged, and both counts of a size are those of one directory. A directory of sizes that cannot be listed refuses as a count does, a listed name that has no size's form refuses the host by that name, and a zero in another spelling than the canonical decimal is no count. No entry at a count's name is opened for data ahead of the read of its type.
//! - STANDING-READS: every other reading of the mark is as it was: no mark and another boot's mark pass with the mark untouched, a malformed mark refuses, and nothing but the proof's certificate reaches the removal of a mark of this boot.
//! - JUDGED-LOOK-UP: a reuse looks for a live node of its name through the descriptor of the `block` directory that was judged, so a cover of the descriptors' directory behind the judgment leaves the node found.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::super::super::quiet::tests::{CALLS, DISABLED, Double, LEFT, ORDER, Scene};
use super::super::binding_tests::on_driver;
use super::super::device::{pooled, unmarked};
use super::super::measure::{
    COUNT_READ, DIRECTORY_JUDGED, UNSTOPPED, Untenured, device as probed, hugepages_pooled,
};
use super::super::measure_steps_tests::{freed, made_host};
use super::super::measure_tests::inputs;
use super::super::owner::Refused;
use super::super::owner_tests::Scratch;
use super::proof::proved;
use super::{Check, Host, OwnerLock, Record, Recorded, quiet, spawn_quiet};
use crate::bind;
use crate::bind::configfs_pin_tests::{NO_MOUNT, in_a_copy_by, mount_code, own_user_namespace};
use crate::bind::fixture::{not_run, run_body};
use crate::native::Unopened;

/// The line of a refused start under a mark of this boot, around what refused.
fn line(why: &str) -> String {
    format!(
        "a driver's stop was unproven in this boot, and no proof of a quiet controller lifts its mark: {why}: reboot the host before the next bind"
    )
}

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
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        fs::create_dir(&state).unwrap();
        let mappings = Record::sample();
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

    /// The recorded controller's address and its recorded PCI pair.
    fn at(&self) -> At<'_> {
        (self.held.bdf(), self.held.0.pci)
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
        fs::read(self.marker()).is_ok_and(|held| held == self.boot.as_bytes())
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

/// A controller's address with the PCI pair its record holds.
type At<'a> = (&'a str, (u16, u16));

/// A start's read of the mark over the scripted controller: the host, the controller, its address with its recorded pair, the directory the owner lock holds, and the boot.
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
        let took = bind::DeviceLock::acquire(&locks, at.0).is_ok();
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
    let marker = place.marker().exists();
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
    let (calls, held) = (double.log().len(), fs::read(place.marker()).ok());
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
    let lifted = !place.marker().exists();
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
        let clear = !place.marker().exists();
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
    fs::remove_dir(place.host.sys().join("kernel/mm/hugepages")).unwrap();
    let absent = place.begin(&double, true);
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
    let gone = "hugepages: kernel/mm/hugepages cannot be listed".to_owned();
    assert_eq!(absent, (Err(Untenured::refused(gone)), 0, None));
}

/// HUGEPAGE-COUNTS: the sizes and their counts are those of the directory that was judged. The judged directory starts with one size whose counts read 0. Behind the judgment it gains the size `hugepages-2048kB` with a surplus count of 1, and a second directory takes its name; that one lists another size alone, with both of its counts at 0. The read refuses by the surplus count that the judged directory holds. A read that lists by the name ahead of the judgment sees no such size and admits the host, one that lists the name again admits it too, and one that takes the listing or the counts alone by the name refuses by a count that it cannot read.
#[test]
fn the_hugepage_counts_are_those_of_the_directory_of_sizes_that_was_judged() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    let sizes = place.host.sys().join("kernel/mm/hugepages");
    fs::rename(sizes.join("hugepages-2048kB"), sizes.join("hugepages-64kB")).unwrap();
    let (planted, aside) = (
        sizes.with_extension("planted"),
        sizes.with_extension("aside"),
    );
    let other = planted.join("hugepages-1048576kB");
    fs::create_dir_all(&other).unwrap();
    for count in ["nr_overcommit_hugepages", "surplus_hugepages"] {
        fs::write(other.join(count), "0\n").unwrap();
    }
    let swap = {
        let sizes = sizes.clone();
        move |judged: &Path| {
            if judged == sizes && planted.exists() {
                let gained = sizes.join("hugepages-2048kB");
                fs::create_dir(&gained).unwrap();
                fs::write(gained.join("nr_overcommit_hugepages"), "0\n").unwrap();
                fs::write(gained.join("surplus_hugepages"), "1\n").unwrap();
                fs::rename(&sizes, &aside).unwrap();
                fs::rename(&planted, &sizes).unwrap();
            }
        }
    };
    DIRECTORY_JUDGED.set(Some(Box::new(swap)));
    let pooled = hugepages_pooled(&place.host);
    DIRECTORY_JUDGED.set(None);
    let named: Vec<_> = (fs::read_dir(&sizes).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(named, ["hugepages-1048576kB"], "the swap ran");
    let surplus = "hugepages: hugepages-2048kB/surplus_hugepages reads 1, above 0";
    assert_eq!(pooled, Err(surplus.to_owned()));
}

/// HUGEPAGE-COUNTS: both counts of a size are those of one directory. Behind the read of a size's first count a second directory takes the size's name in the judged directory. The first holds an overcommit count of 0 and a surplus count of 1, and the second holds the two the other way round. The read refuses by the surplus count of the directory whose overcommit count it read. A read that looks the size's name up again for its second count reads 0 twice and admits the host.
#[test]
fn both_counts_of_a_hugepage_size_are_those_of_one_directory() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    let sizes = place.host.sys().join("kernel/mm/hugepages");
    let size = sizes.join("hugepages-2048kB");
    fs::write(size.join("surplus_hugepages"), "1\n").unwrap();
    let (planted, aside) = (
        sizes.with_extension("planted"),
        sizes.with_extension("aside"),
    );
    fs::create_dir(&planted).unwrap();
    fs::write(planted.join("nr_overcommit_hugepages"), "1\n").unwrap();
    fs::write(planted.join("surplus_hugepages"), "0\n").unwrap();
    let swap = {
        let size = size.clone();
        move |read: &Path| {
            let first = Path::new("hugepages-2048kB/nr_overcommit_hugepages");
            if read == first && planted.exists() {
                fs::rename(&size, &aside).unwrap();
                fs::rename(&planted, &size).unwrap();
            }
        }
    };
    COUNT_READ.set(Some(Box::new(swap)));
    let pooled = hugepages_pooled(&place.host);
    COUNT_READ.set(None);
    let named = fs::read_to_string(size.join("nr_overcommit_hugepages")).unwrap();
    assert_eq!(named, "1\n", "the swap ran");
    let surplus = "hugepages: hugepages-2048kB/surplus_hugepages reads 1, above 0";
    assert_eq!(pooled, Err(surplus.to_owned()));
}

#[test]
fn a_start_with_no_iommu_is_refused_ahead_of_its_environment_where_the_kernel_can_move_a_huge_page()
{
    const HEAD: &str = "registration: Frames: no IOMMU pins a huge page here, and the kernel may move one that a device addresses: ";
    const AREA: &str = "CmaTotal: 65536 kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host";
    const SWITCH: &str = "vm.enable_soft_offline = 1: set vm.enable_soft_offline=0";
    let _quiet = spawn_quiet();
    let place = Place::new();
    let table = "/dev/root / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n";
    place.host.mounts(table);
    let (proc, sys) = (place.host.proc(), place.host.sys());
    let mode = sys.join("module/vfio/parameters");
    fs::create_dir_all(&mode).unwrap();
    fs::write(mode.join("enable_unsafe_noiommu_mode"), "Y\n").unwrap();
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
        seen.push((why, early, !place.marker().exists()));
    }
    let late = place.begin(&double, false);
    let unit = sys.join("class/iommu/dmar0");
    fs::create_dir_all(&unit).unwrap();
    let pinned = place.begin(&double, true);
    fs::remove_dir(&unit).unwrap();
    set("0", "0\n");
    let closed = place.begin(&double, true);
    drop((double, place));
    for (why, early, clear) in seen {
        let refused = Err(Untenured::refused(why.clone()));
        assert_eq!(early, (refused, 0, None), "with no IOMMU");
        assert!(clear, "a mark behind {why}");
    }
    let started = (Ok(()), 1, Some(0));
    assert_eq!(late, started, "both roads open and `early` clear");
    assert_eq!(pinned, started, "both roads open under a guest IOMMU");
    assert_eq!(closed, started, "both roads closed with no IOMMU");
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
    let none = (read(), place.marker().exists());
    fs::write(place.marker(), OTHER).unwrap();
    let stale = (read(), fs::read(place.marker()).ok());
    let unformed = "a mark of no boot";
    fs::write(place.marker(), unformed).unwrap();
    let malformed = (read(), fs::read(place.marker()).ok());
    let pause = |interval| double.paused(interval);
    let at = place.at();
    let same = proved(&place.host, &double, at, pause, &place.state, unformed);
    let same = (same, fs::read(place.marker()).ok());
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

/// A directory at `dir` with both counts of a size at 0.
fn pooled_size(dir: &Path) {
    fs::create_dir(dir).unwrap();
    for count in ["nr_overcommit_hugepages", "surplus_hugepages"] {
        fs::write(dir.join(count), "0\n").unwrap();
    }
}

/// The refusal of a directory of sizes that lists `name`, which has no size's form.
fn no_size(name: &str) -> Result<(), String> {
    Err(format!(
        "hugepages: kernel/mm/hugepages lists {name}, which names no size"
    ))
}

/// HUGEPAGE-COUNTS: a directory of sizes whose one entry has no size's name refuses the host by that name. Both counts below the entry read 0 and the setting reads 0, so the name alone refuses. A read that takes every listed name for a size admits the host, where a host that lists no size is refused.
#[test]
fn a_directory_of_sizes_whose_one_entry_names_no_size_refuses_the_host() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    let sizes = place.host.sys().join("kernel/mm/hugepages");
    fs::rename(sizes.join("hugepages-2048kB"), sizes.join("backup")).unwrap();
    assert_eq!(hugepages_pooled(&place.host), no_size("backup"));
}

/// HUGEPAGE-COUNTS: an entry with no size's name refuses the host beside a size, whichever the listing gives first, so no entry of the directory is passed over. Every count reads 0. The rows are the forms a size's name does not have: another word, a size of 0, a size with a leading zero or a sign, another unit and no unit.
#[test]
fn a_name_of_no_size_beside_a_size_refuses_the_host() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    let sizes = place.host.sys().join("kernel/mm/hugepages");
    let odd = [
        "backup",
        "zz",
        "hugepages-0kB",
        "hugepages-02048kB",
        "hugepages-+2048kB",
        "hugepages-2048KB",
        "hugepages-2048",
        "hugepages-kB",
    ];
    for name in odd {
        pooled_size(&sizes.join(name));
        assert_eq!(hugepages_pooled(&place.host), no_size(name));
        fs::remove_dir_all(sizes.join(name)).unwrap();
    }
    pooled_size(&sizes.join("hugepages-1048576kB"));
    assert_eq!(hugepages_pooled(&place.host), Ok(()), "two sizes");
}

/// HUGEPAGE-COUNTS: the setting and each count are canonical decimals. A zero in another spelling, `00` or `+0`, is a count that cannot be read, at the setting and at each count of a size, with every other count at 0; the kernel's own form, `0` and a line feed, reads as 0.
#[test]
fn a_zero_in_another_spelling_than_the_canonical_decimal_is_no_count() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    let size = (place.host.sys()).join("kernel/mm/hugepages/hugepages-2048kB");
    let rows = [
        (
            place.host.proc().join("sys/vm/nr_overcommit_hugepages"),
            "sys/vm/nr_overcommit_hugepages",
        ),
        (
            size.join("nr_overcommit_hugepages"),
            "hugepages-2048kB/nr_overcommit_hugepages",
        ),
        (
            size.join("surplus_hugepages"),
            "hugepages-2048kB/surplus_hugepages",
        ),
    ];
    for (count, name) in rows {
        for spelling in ["00\n", "+0\n"] {
            fs::write(&count, spelling).unwrap();
            let unread = format!("hugepages: {name} cannot be read as a count");
            assert_eq!(hugepages_pooled(&place.host), Err(unread), "{spelling:?}");
        }
        fs::write(&count, "0\n").unwrap();
        assert_eq!(hugepages_pooled(&place.host), Ok(()), "{name} at 0");
    }
}

const FIFO_WAIT: Duration = Duration::from_secs(5);

/// HUGEPAGE-COUNTS: no entry at a count's name is opened for data ahead of the read of its type. A FIFO stands at a size's surplus count, and a writer waits in a blocking open of it, which the case knows ahead of the read: the writer's thread has told that its next call is the open, and its task sleeps. The read refuses the host by that count as one that cannot be read, and the writer still waits. A read that opens the entry for data without blocking and judges its type after releases the writer. The case then opens the FIFO itself, so the writer ends. It runs in the test's own process and starts none: no call of it waits on the FIFO, since the read under test opens no FIFO, a read that opened it would find the writer there, and the case's own open does not block.
#[test]
fn a_fifo_at_a_count_s_name_is_no_count_and_its_waiting_writer_is_not_released() {
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let _quiet = spawn_quiet();
    let place = Place::new();
    let size = (place.host.sys()).join("kernel/mm/hugepages/hugepages-2048kB");
    let fifo = size.join("surplus_hugepages");
    fs::remove_file(&fifo).unwrap();
    super::super::inputs_tests::fifo(&fifo);
    let (opening, returned) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (told, heard) = std::sync::mpsc::channel();
    let writer = {
        let (fifo, opening, returned) = (fifo.clone(), opening.clone(), returned.clone());
        std::thread::spawn(move || {
            told.send(fs::read_link("/proc/thread-self")).unwrap();
            opening.store(true, Ordering::SeqCst);
            let end = fs::OpenOptions::new().write(true).open(&fifo);
            returned.store(true, Ordering::SeqCst);
            end.map(drop).map_err(|error| error.kind())
        })
    };
    let task = heard.recv_timeout(FIFO_WAIT).expect("the writer");
    let stat = Path::new("/proc")
        .join(task.expect("the writer's task"))
        .join("stat");
    let asleep = || {
        let stat = fs::read_to_string(&stat).expect("the writer's task file");
        let state = stat
            .rsplit_once(") ")
            .map(|(_, fields)| fields.starts_with("S "));
        opening.load(Ordering::SeqCst) && state == Some(true)
    };
    let until = Instant::now() + FIFO_WAIT;
    while !asleep() {
        let waited = Instant::now() < until;
        assert!(waited, "premise: the writer waits in its open");
        std::thread::sleep(Duration::from_millis(1));
    }
    let early = returned.load(Ordering::SeqCst);
    assert!(!early, "premise: the writer's open has not returned");
    let pooled = hugepages_pooled(&place.host);
    std::thread::sleep(Duration::from_millis(300));
    let released = returned.load(Ordering::SeqCst);
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let ended = writer.join().unwrap();
    drop(reader);
    let unread = "hugepages: hugepages-2048kB/surplus_hugepages cannot be read as a count";
    assert_eq!(
        (pooled, released),
        (Err(unread.to_owned()), false),
        "the read, the writer"
    );
    assert_eq!(ended, Ok(()), "the writer's open behind the case's own");
}

const COVERED: &str = "storage::device::spdk::hardware_tests::cell::binding::quiet_tests::a_reuse_finds_its_live_node_under_a_cover_of_the_descriptors_directory";
const COVERED_DEADLINE: Duration = Duration::from_secs(60);

/// The copy's run of the case of the covered descriptors' directory, in a user and mount namespace of its own. It returns 0 behind its assertions, and the code of the namespace or of the mount where this host refuses it.
fn reused_under_covered_descriptors(scratch: &Scratch) -> i32 {
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    let _quiet = spawn_quiet();
    let state = scratch.path().join("state");
    fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(&state));
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let lock = OwnerLock::acquire(&state).unwrap();
    let (nvme, _) = mappings.standing(Check::Current).unwrap();
    on_driver(&host, nvme.bdf(), "vfio-pci");
    let listing = host.sys().join("block");
    fs::write(listing.join("nvme1n1"), "").unwrap();
    let decoy = scratch.path().join("decoy");
    fs::create_dir(&decoy).unwrap();
    let descriptors = Path::new("/proc/thread-self/fd");
    let covered = Rc::new(Cell::new(None));
    let cover = {
        let (listing, covered) = (listing.clone(), Rc::clone(&covered));
        move |judged: &Path| {
            if judged != listing || covered.get().is_some() {
                return;
            }
            let mounted = mount_code(Path::new("none"), descriptors, c"tmpfs", 0);
            if mounted.is_ok() {
                for descriptor in 0..256 {
                    symlink(&decoy, descriptors.join(descriptor.to_string())).unwrap();
                }
            }
            covered.set(Some(mounted));
        }
    };
    DIRECTORY_JUDGED.set(Some(Box::new(cover)));
    let reused = probed(&inputs.base(), &host, &lock);
    DIRECTORY_JUDGED.set(None);
    match covered.get() {
        Some(Ok(())) => {}
        Some(Err(refused)) => return refused,
        None => panic!("premise: the reuse judges the block directory"),
    }
    let held = fs::File::open(&listing).unwrap();
    let named = descriptors.join(held.as_raw_fd().to_string());
    let missed = fs::symlink_metadata(named.join("nvme1n1")).map(drop);
    assert_eq!(
        missed.map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound),
        "premise: under the cover a look-up below a descriptor's name finds no node"
    );
    let live = "nvme1n1 is a live node beside the bound volume";
    assert_eq!(reused.map(|device| device.step), Err(live.to_owned()));
    0
}

/// JUDGED-LOOK-UP: a reuse looks for a live node of its name through the descriptor of the `block` directory that was judged. The judged directory holds the node. Behind the judgment a mount covers the calling thread's `/proc/thread-self/fd`, and a link at each descriptor number leads to an empty directory, so a look-up below a descriptor's name finds no node, which the case checks as its premise. The reuse is refused by the live node. A look-up below the descriptor's name reads no node there and does not refuse by it. The case runs in a one-case child, whose copy makes a user and mount namespace of its own; where the host refuses the mount there, the case is not run, and where it refuses the user namespace, the copies' helper fails the case, as it fails every case of the tree that mounts.
#[test]
fn a_reuse_finds_its_live_node_under_a_cover_of_the_descriptors_directory() {
    run_body(COVERED, COVERED_DEADLINE, || {
        let scratch = Scratch::new();
        let until = Instant::now() + COVERED_DEADLINE / 2;
        match in_a_copy_by(until, || reused_under_covered_descriptors(&scratch)) {
            0 => {}
            NO_MOUNT => not_run("this host refuses a mount in a user and mount namespace"),
            code => panic!("the copy under the cover ended with {code}"),
        }
    });
}
