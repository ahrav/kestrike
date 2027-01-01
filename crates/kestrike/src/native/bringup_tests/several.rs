use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use super::super::ena_reset::tests::Act;
use super::boot_mark::{State, at, laid, watched};
use super::*;
use crate::bind::fixture::Live;
use crate::bind::record_step::{RecordStep, SCRIPT};
use crate::bind::{HeldRanges, ScratchStart};
use crate::host::owners::{Over, Ran};
use crate::host::several::{
    self,
    tests::{UNCONTAINED, admitted_listed},
};
use crate::host::several_start::{self, Cards, tests::World};
use crate::native::bringup::several::{
    DriveStage, LentDrive, SeveralEnded, Stays, bring_up_several, run,
};
use crate::storage::Drive;
use crate::storage::device::held::{HeldRefusal, tests as drives};
use crate::storage::device::{Call, Scripted as Driver};

const FUNCTIONS: [&str; 2] = ["0000:00:06.0", "0000:00:07.0"];
const CONTROLLER_AT: &str = "0000:00:1f.0";
const QUIET: u16 = 0x0402;

fn drive() -> Mappings {
    Mappings {
        eni: None,
        ..mappings(true)
    }
}

fn owners(drive: &Mappings) -> Vec<Mappings> {
    let owner = |bdf: &str| {
        let mut record = mappings(false);
        (record.instance, record.boot) = (drive.instance.clone(), drive.boot.clone());
        record.eni.as_mut().unwrap().eni.bdf = bdf.to_owned();
        record
    };
    FUNCTIONS.map(owner).into()
}

fn listed(process: &Process, controller: &str) -> [Rc<Card>; 2] {
    let functions = FUNCTIONS.map(|bdf| (bdf, PROBED));
    let devices = functions.into_iter().chain([(controller, QUIET)]);
    let listed = devices.map(|(bdf, command)| Listed {
        bdf: bdf.to_owned(),
        dir: Dir::new(command, Some(false)),
        card: Rc::default(),
    });
    process.script.physical.set(true);
    let mut standing = process.script.listed.borrow_mut();
    *standing = listed.collect();
    [Rc::clone(&standing[0].card), Rc::clone(&standing[1].card)]
}

struct Controller {
    script: Rc<Script>,
    lease: Option<DeviceLease>,
    refuses: bool,
    claims: Box<dyn Fn()>,
}

impl Controller {
    fn of(process: &Process) -> Self {
        Self {
            script: Rc::clone(&process.script),
            lease: None,
            refuses: false,
            claims: Box::new(|| {}),
        }
    }
}

impl DriveStage<'static, TestPlatform, Driver> for Controller {
    type Error = Refused;

    fn claim(&mut self) -> Result<(), Refused> {
        (self.claims)();
        (!self.refuses).then_some(()).ok_or(Refused)
    }

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), Refused> {
        let refused = self.script.up(Stage::CallerAttach);
        if !refused || self.script.plants(Plant::KeptAttach) {
            self.lease = Some(registration.device_attached());
        }
        (!refused).then_some(()).ok_or(Refused)
    }

    fn split(
        &mut self,
        _: &ArenaRegistration<'_>,
        _: &BufferArena<TestPlatform>,
    ) -> Result<Drive<'static, Driver>, Refused> {
        assert!(
            self.script.up(Stage::CallerCheck),
            "a case that splits a drive gives a stage with one"
        );
        Err(Refused)
    }

    fn stop(&mut self) -> Result<DeviceStopped, Refused> {
        if self.script.down(ReleaseStage::CallerStop) {
            return Err(Refused);
        }
        self.lease.take().map(DeviceLease::stopped).ok_or(Refused)
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Refused> {
        let refused = self.script.down(ReleaseStage::CallerDetach);
        (!refused).then_some(()).ok_or(Refused)
    }
}

struct Given<'g> {
    drive: &'g Mappings,
    owners: &'g [Mappings],
    lock: &'g OwnerLock,
    lines: &'g Handoff,
    admitted: several::Admitted,
    /// Whether the start laid its mark of the boot ahead of the bring-up.
    lays: bool,
    held: Option<&'g HeldRanges>,
}

fn started<'l, C, R>(
    process: &mut Process,
    given: &Given<'_>,
    stage: &mut C,
    body: impl FnOnce(LentDrive<'_, 'l, Driver>) -> (Ran<Drive<'l, Driver>>, R),
) -> SeveralEnded<R, C::Error>
where
    C: DriveStage<'l, TestPlatform, Driver>,
{
    let platform = TestPlatform::heap(4096);
    process.memory = Some(platform.log());
    // The script gives the platform's log its room with its own lists', ahead of the environment's initialization.
    process.script.give_room(platform.log());
    process.script.asked.borrow_mut().clear();
    let laid = given
        .lays
        .then(|| given.lock.lay_boot_mark(&given.drive.boot).unwrap());
    run(
        &mut process.stages,
        &admitting(),
        several_start::Given {
            lock: given.lock,
            admitted: &given.admitted,
            drive: given.drive,
            cards: &Cards::stated(given.lock, given.owners),
            held: given.held,
            observed: UNCONTAINED,
            laid,
        },
        process.supervisor.clone(),
        given.lines,
        platform,
        &mut EngineBudget::new(usize::MAX),
        stage,
        body,
    )
}

fn handoff() -> (Kept, Handoff) {
    let kept = Kept::default();
    let lines = Handoff::over(kept.clone(), "several", 16, 4096).unwrap();
    (kept, lines)
}

fn unreached<R>(_: LentDrive<'_, 'static, Driver>) -> (Ran<Drive<'static, Driver>>, R) {
    panic!("a refused start lends no drive")
}

fn stages<E: std::fmt::Debug>(release: Result<ReleaseReport, Stays<E>>) -> Vec<ReleaseStage> {
    release.expect("the release ran to its end").stages
}

fn closed(mut drive: Drive<'_, Driver>) -> Drive<'_, Driver> {
    drive.close(1);
    let stopped = (2..10).any(|now| drive.turn(now) == crate::storage::Turn::Stopped);
    assert!(stopped, "the drive's disable is proven");
    drive
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_drive_that_ran_ends_behind_the_reset_of_functions_no_owner_attached_and_a_kept_one_keeps_all()
{
    use ReleaseStage::*;
    let _live = Live::enter();
    let ends = [
        ("0000:e7:11.0", Over::Requested, true, false),
        ("0000:e7:12.0", Over::Requested, false, false),
        ("0000:e7:13.0", Over::Kept, true, false),
        ("0000:e7:14.0", Over::Requested, true, true),
    ];
    for (bdf, over, resets, stuck) in ends {
        let setup = drives::rig(drives::NVME, bdf, drives::DRIVE);
        let drive = setup.lock.mappings().unwrap();
        let mut process = Process::new();
        let scratch = std::mem::replace(&mut process.stages.host.0, setup.host().clone());
        let cards = listed(&process, bdf);
        cards[1].resets.set(resets);
        let detached = Rc::new(Cell::new(false));
        for card in &cards {
            let detached = Rc::clone(&detached);
            let observer = move |act: Act| {
                if act == Act::Control(1) {
                    detached.set(detached.get() || drives::count(Call::Detach) > 0);
                }
            };
            *card.observer.borrow_mut() = Some(Box::new(observer));
        }
        let owners = owners(&drive);
        let (_, lines) = handoff();
        let pool = ScratchStart::new("several-ran");
        let two = std::num::NonZeroU32::new(2).unwrap();
        let held = setup.lock.held_ranges(pool.pool(), two).unwrap();
        let start = held.start().made().unwrap().path().to_owned();
        if stuck {
            std::fs::create_dir(start.join("owner.1/no-file")).unwrap();
        }
        let given = Given {
            drive: &drive,
            owners: &owners,
            lock: &setup.lock,
            lines: &lines,
            admitted: admitted_listed(drives::OWNERS),
            lays: true,
            held: Some(&held),
        };
        let state = State(setup.state.clone());
        let laid = Some(drive.boot.as_bytes().to_vec());
        let mut stage = drives::stage(&setup, &drive);
        let ended = started(&mut process, &given, &mut stage, |lent| {
            assert!(
                lent.report.verified_pages > 0,
                "the holder's arena is verified"
            );
            assert_eq!(
                state.mark(),
                laid,
                "{bdf}: the mark stands while the drive runs"
            );
            let ran = Ran {
                over,
                holder: closed(lent.drive),
                held: Vec::new(),
            };
            (ran, "ran")
        });
        assert_eq!(ended.body.ok(), Some("ran"), "{bdf}");
        assert!(ended.unlifted.is_none(), "{bdf}");
        assert_eq!(
            ended.unreturned.map(|error| error.raw_os_error()),
            stuck.then_some(Some(libc::EISDIR)),
            "{bdf}: a directory that stays behind a proven stop is stated"
        );
        let (whole, live) = (over == Over::Requested && resets, process.mapped());
        let stays = !whole || stuck;
        assert_eq!((ended.stopped, start.exists()), (whole, stays), "{bdf}");
        match (ended.release, over) {
            (Ok(report), Over::Requested) if resets => {
                let order = [
                    PortStop,
                    CallerStop,
                    Undo,
                    CallerDetach,
                    EnvironmentFinish,
                    ArenaRelease,
                ];
                assert_eq!(report.stages, order);
                assert!(cards.iter().all(|card| !card.writes()));
            }
            (Err(Stays::Close(several::Held::Function(why))), Over::Requested) => {
                assert!(
                    why.contains(FUNCTIONS[1]) && !why.contains(FUNCTIONS[0]),
                    "{why}"
                );
                assert!(!cards[0].writes(), "the other function is reset");
            }
            (Err(Stays::Close(several::Held::Loop)), Over::Kept) => {}
            (other, _) => panic!("{bdf}: {other:?}"),
        }
        assert!(
            !detached.get(),
            "{bdf}: each reset stands ahead of the detach"
        );
        assert_eq!(drives::count(Call::Detach), usize::from(whole), "{bdf}");
        assert_eq!(live, usize::from(!whole), "{bdf}: the holder's arena");
        assert_eq!(state.mark(), laid.filter(|_| !whole), "{bdf}");
        assert!(cards.iter().all(|card| card.given().is_empty()), "{bdf}");
        process.stages.host.0 = scratch;
        std::mem::forget(state);
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_refused_step_releases_in_one_order_what_the_steps_ahead_of_it_took_and_stops_every_listed_function()
 {
    use ReleaseStage::*;
    let _live = Live::enter();
    let alone = &FUNCTIONS[..];
    let whole = [
        CallerStop,
        PortStop,
        Undo,
        CallerDetach,
        EnvironmentFinish,
        ArenaRelease,
    ];
    let rows: [(Stage, &[ReleaseStage], &[&str]); 6] = [
        (Stage::Arena, &[], &[]),
        (
            Stage::Registration,
            &[PortStop, EnvironmentFinish, ArenaRelease],
            alone,
        ),
        (
            Stage::CallerAttach,
            &[PortStop, Undo, EnvironmentFinish, ArenaRelease],
            alone,
        ),
        (Stage::Map, &whole, alone),
        (Stage::Verify, &whole, alone),
        (Stage::CallerCheck, &whole, alone),
    ];
    for (stage, released, asked) in rows {
        let (state, drive) = (State::new(), drive());
        let mut process = state.process();
        let lock = process.lock.take().unwrap();
        let cards = listed(&process, CONTROLLER_AT);
        let owners = owners(&drive);
        let (kept, lines) = handoff();
        let given = Given {
            drive: &drive,
            owners: &owners,
            lock: &lock,
            lines: &lines,
            admitted: admitted_listed(2),
            lays: true,
            held: None,
        };
        process.script.fail.set(Some(stage));
        let taken = watched(&process, Vec::new());
        let mut controller = Controller::of(&process);
        let ended = started(&mut process, &given, &mut controller, unreached::<()>);
        SCRIPT.set(None);
        assert_eq!(ended.body, Err(planted(stage)), "{stage:?}");
        assert_eq!(stages(ended.release), released, "{stage:?}");
        assert_eq!(*process.script.asked.borrow(), asked, "{stage:?}");
        assert!(ended.stopped && ended.unlifted.is_none(), "{stage:?}");
        assert_eq!(
            at(&taken, RecordStep::Link),
            [(0, 0)],
            "{stage:?}: the start's mark is the one that is laid"
        );
        assert_eq!(state.mark(), None, "{stage:?}: a whole release lifts it");
        for card in cards.iter().filter(|_| stage != Stage::Arena) {
            assert_eq!(card.given(), [], "{stage:?}: given back under a live queue");
            assert!(!card.writes(), "{stage:?}: a function still writes");
        }
        let memory = process.memory.as_ref().unwrap();
        let held: Vec<usize> = memory.mapped().iter().map(|(_, len)| *len).collect();
        let page = (stage != Stage::Arena).then_some(2 << 20);
        assert_eq!(
            held,
            page.into_iter().collect::<Vec<_>>(),
            "{stage:?}: the one page of the holder"
        );
        let unmaps = usize::from(stage != Stage::Arena);
        assert_eq!(
            (process.unmaps(), process.mapped()),
            (unmaps, 0),
            "{stage:?}"
        );
        assert_eq!(kept.text(), "", "{stage:?}");
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_function_whose_reset_is_not_shown_keeps_the_memory_and_the_mark_and_the_other_function_is_reset()
 {
    let _live = Live::enter();
    for stage in [Stage::Registration, Stage::CallerAttach, Stage::CallerCheck] {
        let (state, drive) = (State::new(), drive());
        let mut process = state.process();
        let lock = process.lock.take().unwrap();
        let cards = listed(&process, CONTROLLER_AT);
        cards[0].resets.set(false);
        let owners = owners(&drive);
        let (kept, lines) = handoff();
        let given = Given {
            drive: &drive,
            owners: &owners,
            lock: &lock,
            lines: &lines,
            admitted: admitted_listed(2),
            lays: true,
            held: None,
        };
        process.script.fail.set(Some(stage));
        let mut controller = Controller::of(&process);
        let ended = started(&mut process, &given, &mut controller, unreached::<()>);
        let Err(Stays::Stage(held)) = ended.release else {
            panic!("{stage:?}: the release is held");
        };
        assert_eq!(
            (held.stage, held.cause),
            (ReleaseStage::PortStop, Cause::Unproven),
            "{stage:?}"
        );
        assert!(!ended.stopped, "{stage:?}: the caller keeps its process");
        assert_eq!(state.mark(), laid(), "{stage:?}: the mark stands");
        assert_eq!((process.unmaps(), process.mapped()), (0, 1), "{stage:?}");
        assert!(!cards[1].writes(), "{stage:?}: every function is asked");
        assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0), "{stage:?}");
        let line = kept.text();
        assert!(
            line.contains(FUNCTIONS[0]) && !line.contains(FUNCTIONS[1]),
            "{stage:?}: {line}"
        );
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_release_step_that_refuses_keeps_the_arena_and_the_mark_and_runs_no_later_step() {
    use ReleaseStage::*;
    let _live = Live::enter();
    let rows = [
        (
            Stage::CallerCheck,
            Plant::Refuse(CallerStop),
            (CallerStop, Cause::Caller(Refused)),
            &[][..],
        ),
        (
            Stage::CallerAttach,
            Plant::KeptAttach,
            (Undo, Cause::CallerUnstopped(1)),
            &[PortStop],
        ),
        (
            Stage::CallerCheck,
            Plant::Refuse(CallerDetach),
            (CallerDetach, Cause::Caller(Refused)),
            &[CallerStop, PortStop, Undo],
        ),
    ];
    for (stage, plant, (at, cause), ran) in rows {
        let (state, drive) = (State::new(), drive());
        let mut process = state.process();
        let lock = process.lock.take().unwrap();
        listed(&process, CONTROLLER_AT);
        let owners = owners(&drive);
        let (_, lines) = handoff();
        let given = Given {
            drive: &drive,
            owners: &owners,
            lock: &lock,
            lines: &lines,
            admitted: admitted_listed(2),
            lays: true,
            held: None,
        };
        process.script.fail.set(Some(stage));
        process.script.plant.set(Some(plant));
        let mut controller = Controller::of(&process);
        let ended = started(&mut process, &given, &mut controller, unreached::<()>);
        let Err(Stays::Stage(held)) = ended.release else {
            panic!("{plant:?}: the release is held");
        };
        assert_eq!((held.stage, held.cause), (at, cause), "{plant:?}");
        assert_eq!(held.ran, ran, "{plant:?}");
        assert!(!ended.stopped, "{plant:?}: the caller keeps its process");
        assert_eq!(state.mark(), laid(), "{plant:?}: the mark stands");
        assert_eq!((process.unmaps(), process.mapped()), (0, 1), "{plant:?}");
        assert!(process.latched(), "{plant:?}");
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_environment_that_fails_behind_its_probe_keeps_the_process_and_the_mark() {
    let _live = Live::enter();
    for (plant, stopped) in [(None, false), (Some(Plant::Unconfigured), true)] {
        let (state, drive) = (State::new(), drive());
        let mut process = state.process();
        let lock = process.lock.take().unwrap();
        listed(&process, CONTROLLER_AT);
        let owners = owners(&drive);
        let (_, lines) = handoff();
        let given = Given {
            drive: &drive,
            owners: &owners,
            lock: &lock,
            lines: &lines,
            admitted: admitted_listed(2),
            lays: true,
            held: None,
        };
        process.script.fail.set(Some(Stage::Environment));
        process.script.plant.set(plant);
        // This thread's count of allocation calls where the environment's stage returned.
        let returned = Rc::new(Cell::new(None));
        let at_exit = Rc::clone(&returned);
        let counted = Box::new(move || at_exit.set(Some(crate::instrument::allocations())));
        process.script.at_exit.replace(Some(counted));
        let mut controller = Controller::of(&process);
        let ended = started(&mut process, &given, &mut controller, unreached::<()>);
        let ended_at = crate::instrument::allocations();
        assert_eq!(ended.stopped, stopped, "{plant:?}");
        let mark = if stopped { None } else { laid() };
        assert_eq!(state.mark(), mark, "{plant:?}");
        assert_eq!(process.latched(), !stopped, "{plant:?}");
        let Ok(report) = ended.release else {
            panic!("{plant:?}: the release ran to its end");
        };
        assert_eq!(report.stages, [ReleaseStage::ArenaRelease], "{plant:?}");
        // Behind a probe the release asks the allocator for nothing: its one stage goes into a list made with the room of a whole release ahead of the environment's stage. The count stands from that stage's return to the bring-up's, and a stage that refused its configuration, which probed nothing, is held to no count.
        let returned = returned.get().expect("the environment's stage returned");
        if !stopped {
            assert_eq!(
                ended_at - returned,
                0,
                "{plant:?}: the allocation calls from the environment stage's return to the bring-up's"
            );
        }
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_is_not_admitted_or_laid_no_mark_reaches_no_device_and_takes_no_memory() {
    let _live = Live::enter();
    let inventory = |named| StartError::Inventory(DataplaneError::Inventory(named));
    type Row = (
        &'static str,
        fn(&mut Vec<Mappings>),
        u8,
        Option<StartError<Refused>>,
    );
    let rows: [Row; 4] = [
        (
            "a count beside the admitted one",
            |_| {},
            3,
            Some(inventory("owners")),
        ),
        (
            "two owners of one function",
            |owners| owners[1] = owners[0].clone(),
            2,
            Some(inventory("shared")),
        ),
        (
            "a refused claim",
            |_| {},
            2,
            Some(StartError::CallerClaim(Refused)),
        ),
        ("a start that laid no mark", |_| {}, 2, None),
    ];
    for (named, change, count, refusal) in rows {
        let (state, drive) = (State::new(), drive());
        let mut process = state.process();
        let lock = process.lock.take().unwrap();
        listed(&process, CONTROLLER_AT);
        let mut owners = owners(&drive);
        change(&mut owners);
        let (_, lines) = handoff();
        let given = Given {
            drive: &drive,
            owners: &owners,
            lock: &lock,
            lines: &lines,
            admitted: admitted_listed(count),
            lays: refusal.is_some(),
            held: None,
        };
        let mut controller = Controller::of(&process);
        controller.refuses = refusal == Some(StartError::CallerClaim(Refused));
        let ended = started(&mut process, &given, &mut controller, unreached::<()>);
        match refusal {
            Some(refusal) => assert_eq!(ended.body, Err(refusal), "{named}"),
            None => assert!(
                matches!(ended.body, Err(StartError::BootMark(_))),
                "{named}"
            ),
        }
        assert_eq!(process.script.log.take(), [], "{named}: no stage is called");
        let memory = process.memory.as_ref().unwrap();
        assert!(memory.all().is_empty(), "{named}: no call of the platform");
        assert!(!process.latched(), "{named}: the environment is unspent");
        assert_eq!(
            state.mark(),
            None,
            "{named}: no device is taken, so the mark is lifted"
        );
    }
}

#[test]
fn the_native_library_takes_the_start_s_own_directory_of_the_ranges_and_none_where_no_range_is_held()
 {
    use crate::native::bringup::several::library;

    let scratch = crate::bind::ScratchStart::new("several-library");
    let two = std::num::NonZeroU32::new(2).unwrap();
    let ranges = scratch.lock.held_ranges(scratch.pool(), two).unwrap();
    let given = library(Some(&ranges)).expect("a process with held ranges");
    assert!(
        Arc::ptr_eq(&given, ranges.start()),
        "the native library is given the start that the ranges lie in"
    );
    let own = given.made().expect("the start's directory is made");
    let own = own.path().to_owned();
    let of = |k: u32| {
        let made = ranges.range(k).and_then(|range| range.made());
        made.expect("the range's directory").path().to_owned()
    };
    assert!(
        own != of(0) && own != of(1) && of(0) != of(1),
        "the library's directory and each range's are three"
    );
    assert_eq!(
        [of(0).parent(), of(1).parent()],
        [Some(own.as_path()); 2],
        "each range's directory lies in the start's own, which holds the library's files"
    );
    let rings = own.join("rtemap_0");
    std::fs::write(&rings, b"a page of the library's heap").unwrap();
    assert!(
        matches!(ranges.clear_behind(false), Ok(None)) && rings.is_file(),
        "behind a close that kept the drive the library's file stands with the ranges'"
    );
    std::fs::remove_file(&rings).unwrap();
    assert!(library(None).is_none());
}

/// Each owner's record names a network function of its own. The bring-up is refused at its first claim, and behind the
/// attach of the controller with every function shown stopped and with one that is not.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_bring_up_takes_one_start_s_mark_records_locks_and_directories_and_gives_them_back_behind_every_stop()
 {
    let _live = Live::enter();
    let ends = [
        (None, true, false),
        (None, true, true),
        (Some(Stage::CallerAttach), true, false),
        (Some(Stage::CallerAttach), false, false),
    ];
    for (stage, resets, stuck) in ends {
        let [first, second] = &owners(&drive())[..] else {
            unreachable!("two owners")
        };
        let world = Rc::new(World::over(true, [first.clone(), second.clone()]));
        let mut process = Process::new();
        let controller_at = world.drive.nvme.as_ref().unwrap().bdf.clone();
        listed(&process, &controller_at)[1].resets.set(resets);
        process.script.fail.set(stage);
        let ready = world.ready();
        if stuck {
            let range = ready.held().unwrap().range(1).unwrap().made().unwrap();
            std::fs::create_dir(range.path().join("no-file")).unwrap();
        }
        let mut controller = Controller::of(&process);
        controller.refuses = stage.is_none();
        let seen = Rc::new(RefCell::new(None));
        let (at_claim, read) = (Rc::clone(&seen), Rc::clone(&world));
        controller.claims = Box::new(move || {
            let locks = [0, 1].map(|owner| OwnerLock::acquire(&read.owner(owner)).is_err());
            let mark = std::fs::read_to_string(read.mark()).ok();
            *at_claim.borrow_mut() = Some((mark, locks, read.starts()));
        });
        let (_, lines) = handoff();
        let ended = run(
            &mut process.stages,
            &admitting(),
            ready.given().unwrap(),
            process.supervisor.clone(),
            &lines,
            TestPlatform::heap(4096),
            &mut EngineBudget::new(usize::MAX),
            &mut controller,
            unreached::<()>,
        );
        let named = format!("{stage:?}, the functions reset: {resets}");
        assert_eq!(
            seen.take(),
            Some((Some(world.drive.boot.clone()), [true; 2], 1)),
            "{named}: the first claim stands behind the start's own mark, locks and directory"
        );
        let given = [controller_at.as_str(), FUNCTIONS[0], FUNCTIONS[1]]
            .map(|bdf| crate::native::pci_address(bdf).unwrap());
        assert_eq!(
            process.script.listing.borrow().as_deref(),
            Some(&given[..]),
            "{named}: the devices are the ones that the start's records name"
        );
        assert_eq!(ended.stopped, resets, "{named}");
        assert_eq!(
            (world.mark().exists(), world.starts()),
            (!resets, usize::from(!resets || stuck)),
            "{named}: the mark goes behind every proven stop, and the directories that can go with it"
        );
        assert_eq!(
            (ended.unlifted.is_some(), ended.unreturned.is_some()),
            (false, stuck),
            "{named}: a directory that stays is stated"
        );
    }
}

/// One function of the first bring-up is not shown stopped, so the start's files hold memory that it may still write.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_a_bring_up_took_gives_nothing_back_at_a_second_one_or_when_it_is_undone() {
    let _live = Live::enter();
    let [first, second] = &owners(&drive())[..] else {
        unreachable!("two owners")
    };
    let world = World::over(true, [first.clone(), second.clone()]);
    let mut process = Process::new();
    let controller_at = world.drive.nvme.as_ref().unwrap().bdf.clone();
    listed(&process, &controller_at)[1].resets.set(false);
    process.script.fail.set(Some(Stage::CallerAttach));
    let ready = world.ready();
    let mut controller = Controller::of(&process);
    let (_, lines) = handoff();
    let ended = run(
        &mut process.stages,
        &admitting(),
        ready.given().unwrap(),
        process.supervisor.clone(),
        &lines,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
        &mut controller,
        unreached::<()>,
    );
    let stand = |at: &str| {
        let stands = (world.mark().exists(), world.starts());
        assert_eq!(stands, (true, 1), "{at}: the mark and the files stand");
    };
    assert!(!ended.stopped, "premise: a function is not shown stopped");
    stand("the first bring-up's end");
    let again = bring_up_several(
        &admitting(),
        &ready,
        process.supervisor.clone(),
        &lines,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
        &mut controller,
        unreached::<()>,
    );
    stand("a second bring-up");
    assert!(
        !again.stopped,
        "it shows no stop of what the first one left"
    );
    let taken =
        "a bring-up took this start already, so this one takes no device and gives nothing back";
    assert_eq!(
        again.body.err(),
        Some(StartError::BootMark(taken.to_owned()))
    );
    let said = ready.undone();
    stand("the start undone");
    assert_eq!(
        said,
        ["a bring-up took this start, so its files and its mark stay as that one's end left them"]
    );
}

pub(crate) struct Raise<'r> {
    pub(crate) host: &'r Host,
    pub(crate) ready: &'r several_start::Readied,
    pub(crate) lines: &'r Handoff,
    pub(crate) fails: Option<Stage>,
}

pub(crate) fn raised<'l, C, R>(
    of: &Raise<'_>,
    stage: &mut C,
    body: impl FnOnce(LentDrive<'_, 'l, Driver>) -> (Ran<Drive<'l, Driver>>, R),
) -> SeveralEnded<R, C::Error>
where
    C: DriveStage<'l, TestPlatform, Driver>,
{
    let mut process = Process::new();
    process.stages.host.0 = of.host.clone();
    process.script.fail.set(of.fails);
    let controller = of.ready.drive().nvme.as_ref().unwrap().bdf.clone();
    let records = of.ready.cards().records();
    let functions = records.iter().map(|record| {
        let function = &record.eni.as_ref().unwrap().eni;
        (function.bdf.clone(), PROBED)
    });
    let devices = functions.chain([(controller, QUIET)]);
    let listed = devices.map(|(bdf, command)| Listed {
        bdf,
        dir: Dir::new(command, Some(false)),
        card: Rc::default(),
    });
    *process.script.listed.borrow_mut() = listed.collect();
    run(
        &mut process.stages,
        &config(),
        of.ready.given().unwrap(),
        process.supervisor.clone(),
        of.lines,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
        stage,
        body,
    )
}
