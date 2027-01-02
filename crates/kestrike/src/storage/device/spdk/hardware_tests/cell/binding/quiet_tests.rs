//! The cell's start under a stop mark of this boot: the proof of a quiet controller ahead of the environment, the mark's lift by that proof alone, the host's hugepage counts, and the cause of an environment that does not initialize.
//!
//! The cases run the start path's own function, `unmarked`, with the read a start makes of the mark, [`proved`], over the scripted controller of the proof's own cases, and with the environment's start behind [`pooled`], on a host rooted in a scratch directory. They hold eleven obligations:
//!
//! - ADMITTED-BEHIND-THE-PROOF: a start under a mark of this boot starts its environment only behind the proof's whole order, with the mark removed by the proof's last step and the lock of the controller's address given back.
//! - REFUSED-WITH-THE-MARK: each refusal, of a step of the proof, of a competing lock or of a hugepage count, leaves the mark with its bytes and starts no environment, in a line that names what refused and ends with the standing words on the reboot.
//! - COMPETING-LOCK: a second incarnation, which holds the owner lock, and a bind, which holds the lock of the controller's address, each keep the proof from its first call of the controller.
//! - IDENTITY: a function at the recorded address whose PCI pair is not the record's, or cannot be read, is refused ahead of any call of it, with the mark kept.
//! - INSTANCE: On both boot-mark paths, start rejects an instance-mark mismatch before any controller call or environment startup. For a record without an instance mark, start preserves a current-boot mark and rejects the record on the marked path. On the unmarked path, start accepts that record if the PCI pair matches.
//! - SAME-INSTANCE: under a mark of this boot the registers that the device file opens are read only behind a look that shows the bound instance. A function that takes the recorded address between the claim and the open of its device file, and a mark that cannot be read behind that open, are refused at step 3 with nothing written, the mark kept and no environment. A function that takes the address at the open of its config ends the proof at the first step that fails: at its shape, at the open of its device file, and at the look only where both passed.
//! - RECORDED-PAIR: under a mark of this boot a record whose kind and PCI pair have no row of the driver's identity table, or whose serial breaks its row's rule, is refused under the lock of the controller's address, behind the claim's own refusals and ahead of the hugepage counts and of any call of the controller, with the mark kept and no environment.
//! - REMOVAL-CUT: a start that ends between the removal's rename of the mark aside and its unlink leaves the mark's bytes at the aside name and nothing at the mark's name, and the next start reads no mark.
//! - HUGEPAGE-COUNTS: a count of hugepages outside a reserved pool that reads above 0, or reads as no count, refuses the proof, and refuses the environment of a start on a host with no IOMMU, which writes no mark.
//! - STANDING-READS: every other reading of the mark is as it was: no mark and another boot's mark pass with the mark untouched, a malformed mark refuses, and nothing but the proof's certificate reaches the removal of a mark of this boot.
//! - NAMED-CAUSE: a start whose environment's initialization fails is refused under `environment`, and the refusal's reason and the start's one line on the error stream hold the words by which the initialization's error names its cause.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use super::super::super::super::marked_start::tests::Exchanging;
use super::super::super::super::quiet::Controller;
use super::super::super::super::quiet::tests::{CALLS, DISABLED, Double, LEFT, ORDER, Scene};
use super::super::device::{initialized, pooled, unmarked};
use super::super::measure::{UNSTOPPED, Untenured, marked};
use super::super::measure_steps_tests::{freed, made_host};
use super::super::owner::{Refused, cpus_of};
use super::super::owner_tests::Scratch;
use super::super::said::{Deferred, waiting};
use super::super::state;
use super::proof::proved;
use super::{Check, Host, OwnerLock, Record, Recorded, held_state, quiet, spawn_quiet};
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

/// The start's read over a function that another takes the place of between the claim of its address and the open of its device file: from that open on the host shows another instance mark at the recorded address.
fn exchanged(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    let function = Exchanging {
        function: double,
        exchange: Some((&host.0, &at.0.bdf)),
    };
    let pause = |interval| double.paused(interval);
    proved(host, &function, at, pause, state, boot)
}

/// A controller whose host shows `shows` as the instance mark at the recorded address from one of the proof's two opens on: from the open of the config where `early` is set, ahead of the shape's read, and from the open of the device file where it is clear.
struct Reshown<'a> {
    function: &'a Double,
    entry: PathBuf,
    shows: &'static str,
    early: bool,
}

impl Reshown<'_> {
    fn at(&self, early: bool) {
        if self.early == early {
            fs::write(&self.entry, self.shows).unwrap();
        }
    }
}

impl Controller for Reshown<'_> {
    type Config = <Double as Controller>::Config;
    type Registers = <Double as Controller>::Registers;

    fn config(&self) -> io::Result<Self::Config> {
        self.at(true);
        self.function.config()
    }

    fn registers(&self) -> Result<Self::Registers, Unopened> {
        self.at(false);
        self.function.registers()
    }
}

/// The start's read over `double` behind a [`Reshown`] of the host's entry for the instance mark at the recorded address.
fn reshown(
    (shows, early): (&'static str, bool),
    host: &Host,
    double: &Double,
    at: At<'_>,
    (state, boot): (&Path, &str),
) -> Result<(), String> {
    let function = Reshown {
        function: double,
        entry: host.0.pci(&at.0.bdf).join(bind::INSTANCE_MARK),
        shows,
        early,
    };
    let pause = |interval| double.paused(interval);
    proved(host, &function, at, pause, state, boot)
}

/// The start's read over a function that another takes the place of at the open of its config: from that open on the host shows another instance mark at the recorded address.
fn exchanged_early(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    reshown(("4712\n", true), host, double, at, (state, boot))
}

/// The start's read over a function whose instance mark cannot be read behind the open of its device file: from that open on the host's entry for the mark holds no number.
fn unread(
    host: &Host,
    double: &Double,
    at: At<'_>,
    state: &Path,
    boot: &str,
) -> Result<(), String> {
    reshown(("no mark\n", false), host, double, at, (state, boot))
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

/// ADMITTED-BEHIND-THE-PROOF: under a killed owner's mark the start walks the proof's whole order, the proof's last step removes the mark, and only then the environment starts, once. A try of the lock of the controller's address at each of the proof's three pauses, between the disable's write and the certificate, is refused, and the lock is free again for the driver's attach behind the start: one try takes it, under the case's hold of the spawn guard.
#[test]
fn a_start_under_a_mark_of_this_boot_starts_its_environment_behind_the_proof_that_lifts_the_mark() {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let (began, starts, ahead) = place.begin_by(&double, true, locked);
    let (log, writes) = (double.log(), double.writes());
    let address = place.address().map(drop);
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
    let lifted = !place.marker().exists();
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

/// The refusal behind the open of the device file: the host shows another instance at the recorded address than the claim saw.
const EXCHANGED: &str = "step 3 (the function's device file): the function behind the open shows another instance mark than its bind recorded";

/// SAME-INSTANCE: the claim holds the function at the recorded address to the recorded instance once, and the proof opens the device file by the address behind it. A function that takes the address between the two is refused behind that open, at step 3: the proof's calls end with the open, no register is read and none written, the mark stands with its bytes and no environment starts. Over the recorded instance the same start is admitted behind the proof's whole order and its one write.
#[test]
fn a_function_exchanged_between_the_claim_and_the_open_is_refused_behind_the_open_with_the_mark_kept()
 {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let other = place.begin_by(&double, true, exchanged);
    let left = (double.log(), double.writes(), place.marked());
    let shown = place.host.0.pci(place.held.bdf()).join(bind::INSTANCE_MARK);
    fs::write(&shown, BOUND).unwrap();
    let recorded = Double::over(Scene::killed());
    let same = place.begin(&recorded, true);
    let behind = (recorded.log(), recorded.writes(), place.marker().exists());
    drop((double, recorded, place));
    let opened = ORDER[..3].to_vec();
    assert_eq!(
        left,
        (opened, vec![], true),
        "the calls end with the open, nothing is written and the mark stands"
    );
    let kept = Err(Untenured::marked(line(EXCHANGED)));
    assert_eq!(other, (kept, 0, None), "the exchanged function");
    assert_eq!(same, (Ok(()), 1, Some(CALLS)), "the recorded instance");
    let whole = ORDER[..CALLS].to_vec();
    assert_eq!(
        behind,
        (whole, vec![DISABLED], false),
        "the proof's whole order, its one write and the mark's lift"
    );
}

/// SAME-INSTANCE, for a function that takes the address at the open of its config, ahead of the shape's read: the look stands behind the open of the device file alone, so the proof ends at the first step that fails. Over a function that advertises function-level reset that step is its shape, step 2. Over one whose shape passes and whose group has another holder it is the open of the device file, by the open's own line. Over one whose shape passes and whose device file opens it is the look, by the line of an exchanged function. The calls end with that step, nothing is written, the mark stands with its bytes and no environment starts.
#[test]
fn a_function_exchanged_at_the_open_of_its_config_ends_the_proof_at_the_first_step_that_fails_with_the_mark_kept()
 {
    let _quiet = spawn_quiet();
    let legs: [(Plant, &str, usize); 3] = [
        (
            |scene| scene.flr = true,
            "step 2 (the function's shape): the function-level-reset bit reads set",
            2,
        ),
        (
            |scene| scene.unopened = Some(|| Unopened::Busy),
            "step 3 (the function's device file): the group has another holder",
            3,
        ),
        (|_| (), EXCHANGED, 3),
    ];
    let mut seen = Vec::new();
    for (plant, _, _) in legs {
        let place = Place::new();
        place.killed();
        let mut scene = Scene::killed();
        plant(&mut scene);
        let double = Double::over(scene);
        let began = place.begin_by(&double, true, exchanged_early);
        seen.push((began, double.log(), double.writes(), place.marked()));
    }
    let held = legs.map(|(_, why, calls)| {
        let kept = Err(Untenured::marked(line(why)));
        let (calls, writes) = (ORDER[..calls].to_vec(), Vec::<u32>::new());
        ((kept, 0u32, None::<usize>), calls, writes, true)
    });
    assert_eq!(
        seen, held,
        "the start's end, the calls, the writes and the mark, at the shape, at the open and at the look"
    );
}

/// SAME-INSTANCE, for a mark that cannot be read: behind the open of the device file the host's entry for the instance mark holds no number, so the look reads no mark. The proof ends at step 3 by the line of an exchanged function, which stands for a mark that could not be read as well: its calls end with the open, nothing is written, the mark stands with its bytes and no environment starts.
#[test]
fn a_mark_that_cannot_be_read_behind_the_open_of_the_device_file_is_refused_there_with_the_mark_kept()
 {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let began = place.begin_by(&double, true, unread);
    let left = (double.log(), double.writes(), place.marked());
    drop((double, place));
    assert_eq!(
        left,
        (ORDER[..3].to_vec(), vec![], true),
        "the calls end with the open, nothing is written and the mark stands"
    );
    let kept = Err(Untenured::marked(line(EXCHANGED)));
    assert_eq!(began, (kept, 0, None), "a mark that reads as no number");
}

/// The words of the unwind that ends a start at the removal's seam.
const ENDED: &str = "the start ended between the removal's rename and its unlink";

/// REMOVAL-CUT: the removal renames the mark aside ahead of its unlink. A start that ends between the two, by an unwind at the removal's seam ahead of the discard, has made the proof's every call and its one write and started no environment, and it leaves the mark's bytes at its process's aside name and nothing at the mark's name. The next start reads no mark there: it calls no controller and starts its environment, and the entry at the aside name stands with its bytes.
#[test]
fn a_start_that_ends_between_the_removal_s_rename_and_its_unlink_leaves_the_bytes_aside_and_the_next_start_reads_no_mark()
 {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let starts = Cell::new(0u32);
    let start = |nvme: &Recorded| {
        starts.set(starts.get() + 1);
        Ok(nvme.clone())
    };
    let read = |held: &Path, boot: &str| proof(&place.host, &double, place.at(), held, boot);
    state::DISCARDING.set(Some(Box::new(|| panic!("{ENDED}"))));
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let at = (place.state.as_path(), place.boot.as_str());
        let start = pooled(&place.host, true, start);
        unmarked(&place.host, at, &place.held, read, start).map(drop)
    }));
    let reached = state::DISCARDING.take().is_none();
    let ended = cut.err().map(|payload| payload.downcast::<String>().ok());
    let aside = format!("{UNSTOPPED}.{}.aside", std::process::id());
    let aside = place.state.join(aside);
    let left = (double.log(), double.writes(), starts.get());
    let named = (place.marker().exists(), fs::read(&aside).ok());
    let next = Double::over(Scene::killed());
    let began = place.begin(&next, true);
    let behind = (place.marker().exists(), fs::read(&aside).ok());
    let boot = Some(place.boot.clone().into_bytes());
    drop((double, next, place));
    assert!(reached, "the removal reached its seam ahead of the discard");
    let unwound = Some(Some(Box::new(ENDED.to_owned())));
    assert_eq!(ended, unwound, "the start ended by the seam's unwind");
    assert_eq!(
        left,
        (ORDER[..CALLS].to_vec(), vec![DISABLED], 0),
        "the proof's every call, its one write and no environment"
    );
    assert_eq!(named, (false, boot.clone()), "the bytes stand aside");
    assert_eq!(
        began,
        (Ok(()), 1, Some(0)),
        "the next start reads no mark and calls no controller"
    );
    assert_eq!(behind, (false, boot), "the entry aside stands");
}

/// The refusal of a record whose kind and PCI pair the driver's identity table does not list: the pair stands in the table in a row of kind `nvme` alone.
const NO_ROW: &str = "the mapped device entry: the driver's identity table holds no row for its kind and its PCI pair 1d0f:cd01";

/// A record of kind `ebs` that holds the pair of [`NO_ROW`], with the instance mark of its bind.
fn unlisted() -> Record {
    let mut mappings = bind::mappings_tests::marked(Record::sample().0);
    mappings.nvme.as_mut().unwrap().pci = (0x1d0f, 0xcd01);
    Record(mappings)
}

/// RECORDED-PAIR: under a mark of this boot the record is held to the driver's identity table under the lock of the controller's address, behind the claim and ahead of the hugepage counts and of any call of the controller. A record whose kind and PCI pair have no row is refused by a line that names the pair where the function at the address shows that pair and the recorded instance, which the claim passes on, and the refusal gives the lock back: one try takes it, under the case's hold of the spawn guard. One surplus count of the host reads above 0 throughout, and no leg ends by the count's line. Under a bind's lock of the address the start ends by the lock's line, and by the record's line again behind it. The controller is not called and nothing is written, the mark stands with its bytes, and no environment starts.
#[test]
fn a_record_whose_pair_has_no_row_of_the_driver_s_table_is_refused_under_the_address_lock_with_the_mark_kept()
 {
    let _quiet = spawn_quiet();
    let place = Place::of(unlisted());
    fs::write(place.pair("device"), "0xcd01\n").unwrap();
    let surplus = "kernel/mm/hugepages/hugepages-2048kB/surplus_hugepages";
    fs::write(place.host.sys().join(surplus), "1\n").unwrap();
    place.killed();
    let double = Double::over(Scene::killed());
    let unlisted = place.begin(&double, true);
    let bind = place.address();
    let under_a_bind = place.begin(&double, true);
    let bind = bind.map(drop);
    let behind = place.begin(&double, true);
    let left = (double.log().len(), double.writes().len(), place.marked());
    drop((double, place));
    let refused = |why: &str| (Err(Untenured::marked(line(why))), 0, None);
    assert_eq!(unlisted, refused(NO_ROW), "a pair with no row of the kind");
    assert_eq!(
        bind,
        Ok(()),
        "the refusal gave the lock of the address back"
    );
    let held = "the lock of the controller's address: WouldBlock";
    assert_eq!(under_a_bind, refused(held), "under a bind's lock");
    assert_eq!(behind, refused(NO_ROW), "behind the bind's lock");
    assert_eq!(left, (0, 0, true), "the calls, the writes and the mark");
}

/// RECORDED-PAIR, over a function of another pair: the claim's refusal stands ahead of the record's. A record whose pair has no row, over a function at the recorded address that shows another pair, ends by the line that names the pair read, under the address lock, as every function of another pair does. Over a function that shows the record's own pair the same record ends by the record's line. Neither calls the controller or writes, the mark stands with its bytes, and no environment starts.
#[test]
fn a_record_with_no_row_over_a_function_of_another_pair_is_refused_by_the_line_that_names_the_pair_read()
 {
    let _quiet = spawn_quiet();
    let place = Place::of(unlisted());
    place.killed();
    let double = Double::over(Scene::killed());
    let other = place.begin(&double, true);
    fs::write(place.pair("device"), "0xcd01\n").unwrap();
    let own = place.begin(&double, true);
    let left = (double.log().len(), double.writes().len(), place.marked());
    drop((double, place));
    let other_pair = "the function at the recorded address: its PCI pair reads 1d0f:8061, and the record holds 1d0f:cd01";
    let refused = |why: &str| (Err(Untenured::marked(line(why))), 0, None);
    assert_eq!(other, refused(other_pair), "a function of another pair");
    assert_eq!(own, refused(NO_ROW), "a function of the record's own pair");
    assert_eq!(left, (0, 0, true), "the calls, the writes and the mark");
}

/// RECORDED-PAIR, for the row's serial rule, at the read of the mark alone: the start's own path turns a serial of another volume away at its admission, ahead of this read, so the case makes the read itself, under the owner's lock of the state directory and over the directory that lock holds, as the start does. Over a record of the recorded pair and instance whose serial is another volume's, the read is refused by that rule with no call of the controller and nothing written, and the mark stands with its bytes.
#[test]
fn a_record_whose_serial_breaks_its_row_s_rule_is_refused_by_the_read_of_the_mark_with_the_mark_kept()
 {
    let _quiet = spawn_quiet();
    let place = Place::new();
    place.killed();
    let double = Double::over(Scene::killed());
    let mut entry = place.held.0.clone();
    entry.serial = "vol0123456789abcdef9".to_owned();
    let pause = |interval| double.paused(interval);
    let at = (&entry, place.held.1.marks.nvme);
    let lock = freed(|| OwnerLock::acquire(&place.state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    let held = held_state(&lock);
    let misnamed = proved(&place.host, &double, at, pause, &held, &place.boot);
    drop(lock);
    let left = (double.log().len(), double.writes().len(), place.marked());
    drop((double, place));
    let rule = "the mapped device entry: its serial breaks the rule of its row of the driver's identity table";
    assert_eq!(misnamed, Err(line(rule)), "a serial of another volume");
    assert_eq!(left, (0, 0, true), "the calls, the writes and the mark");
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
        seen.push((why, early, late, !place.marker().exists()));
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
