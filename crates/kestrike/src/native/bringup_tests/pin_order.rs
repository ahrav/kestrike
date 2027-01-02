//! The start's pin over a made kernel and a made library: each frame is read
//! behind its range's pin, a pin that fails ends the start ahead of the
//! environment's stage, and the pin ends where the devices' memory access has
//! ended. Each case runs in a child of its own, since the pin's table is the
//! process's.

use super::*;

const CHILD: Duration = Duration::from_secs(120);

/// The page the made library takes while the body runs, as a heap that grows behind the start.
const GROWN: usize = STARTED[1] + LIBRARY_PAGE;

/// A fresh process on a host with no guest IOMMU whose pin runs over `made`.
fn process_over(made: &Made) -> Process {
    let process = Process::new();
    process.script.physical.set(true);
    *process.script.made.borrow_mut() = Some(made.clone());
    process
}

/// One start to its end over `made`. The made library takes [`STARTED`] inside the environment's initialization. In the body it takes [`GROWN`], frees it and takes it again. The value is the arena's range and whether the ring had ended when the arena's unmap began.
fn run_to_its_end(made: &Made) -> ((usize, usize), bool) {
    let mut process = process_over(made);
    let (library, journal) = (made.library.clone(), made.journal.clone());
    let ended_ahead = Rc::new(Cell::new(false));
    let seen = Rc::clone(&ended_ahead);
    let ahead_of_the_unmap = move || seen.set(journal.events().last() == Some(&Event::End));
    process.stages.inside_release = Some(Box::new(ahead_of_the_unmap));
    let (ended, _) = process.start(None, None, &admitting(), |dataplane, _| {
        let backing = dataplane.arena.backing();
        let arena = (backing.base().as_ptr().addr(), backing.extent());
        assert!(library.take(GROWN, LIBRARY_PAGE), "the grown page");
        library.free(GROWN, LIBRARY_PAGE);
        assert!(library.take(GROWN, LIBRARY_PAGE), "the page taken again");
        (Returned::Transport(dataplane.transport), arena)
    });
    let arena = ended.body.expect("the start reached its body");
    assert_eq!(released(ended.release), release_of(&UP));
    (arena, ended_ahead.get())
}

const ORDER: &str = concat!(
    "native::bringup_tests::pin_order::",
    "each_frame_is_read_behind_its_range_s_pin_at_the_start_and_at_a_later_growth",
);

/// Over the made kernel and library, a start on a host with no guest IOMMU
/// reads each frame behind the pin of its range: the arena's frames at the
/// registration, the frames of the pages the library takes inside the
/// environment's initialization, and the frame of a page the library takes
/// later, while the body runs. The journal holds every pin, unpin and frame
/// read in order, and no read's range holds a byte outside the ranges pinned
/// at that moment. A page the library frees leaves the table and is pinned
/// again when the library takes it again. The ring ends ahead of the arena's
/// unmap.
///
/// The case rejects a start that pins behind its environment's
/// initialization and one that pins the arena alone: the two cases below run
/// those orders and read frames outside every pin.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_frame_is_read_behind_its_range_s_pin_at_the_start_and_at_a_later_growth() {
    run_in_scratch(ORDER, CHILD, || {
        let made = Made::new();
        let ((base, extent), ended_ahead) = run_to_its_end(&made);
        let events = made.journal.events();
        assert_eq!(made.journal.unpinned_reads(), [], "{events:?}");
        assert_eq!(events.first(), Some(&Event::Pin(base, extent)));
        let page = |at: usize| (at, LIBRARY_PAGE);
        let reads: Vec<(usize, usize)> = events
            .iter()
            .filter_map(|event| match *event {
                Event::Frame(va, len) => Some((va, len)),
                _ => None,
            })
            .collect();
        let read = [
            page(STARTED[0]),
            page(STARTED[1]),
            (base, extent),
            page(GROWN),
            page(GROWN),
        ];
        assert_eq!(reads, read, "{events:?}");
        let grown: Vec<&Event> = events
            .iter()
            .filter(|event| {
                let (Event::Pin(va, _) | Event::Unpin(va, _) | Event::Frame(va, _)) = **event
                else {
                    return false;
                };
                va == GROWN
            })
            .collect();
        let (pin, frame) = (
            Event::Pin(GROWN, LIBRARY_PAGE),
            Event::Frame(GROWN, LIBRARY_PAGE),
        );
        let unpin = Event::Unpin(GROWN, LIBRARY_PAGE);
        assert_eq!(grown, [&pin, &frame, &unpin, &pin, &frame], "{events:?}");
        assert!(ended_ahead, "the ring ended ahead of the arena's unmap");
        assert_eq!(events.last(), Some(&Event::End));
        assert!(!pin::covers(base, extent));
    });
}

const LATE: &str = concat!(
    "native::bringup_tests::pin_order::",
    "a_pin_behind_the_environment_s_initialization_shows_frames_read_outside_every_pin",
);

/// The control of the order's judge for a pin behind the first read: a start
/// whose pin begins once the environment's initialization returned runs to
/// its end, and the journal shows the frames of the library's first pages
/// read outside every pin.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_pin_behind_the_environment_s_initialization_shows_frames_read_outside_every_pin() {
    run_in_scratch(LATE, CHILD, || {
        let mut made = Made::new();
        made.late = true;
        run_to_its_end(&made);
        let outside = STARTED.map(|page| Event::Frame(page, LIBRARY_PAGE));
        assert_eq!(made.journal.unpinned_reads(), outside);
    });
}

const ALONE: &str = concat!(
    "native::bringup_tests::pin_order::",
    "a_pin_of_the_arena_alone_shows_the_library_s_frames_read_outside_every_pin",
);

/// The control of the order's judge for a pin of the arena alone: under a
/// library that was given no page hold the start runs to its end, and the
/// journal shows each frame of the library's pages read outside every pin,
/// at the start and at the later growth.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_pin_of_the_arena_alone_shows_the_library_s_frames_read_outside_every_pin() {
    run_in_scratch(ALONE, CHILD, || {
        let mut made = Made::new();
        made.setter = Setter::Drops;
        run_to_its_end(&made);
        let outside = [STARTED[0], STARTED[1], GROWN, GROWN];
        let outside = outside.map(|page| Event::Frame(page, LIBRARY_PAGE));
        assert_eq!(made.journal.unpinned_reads(), outside);
    });
}

const REFUSED: &str = concat!(
    "native::bringup_tests::pin_order::",
    "a_pin_that_fails_ends_the_start_by_name_ahead_of_the_environment_s_stage",
);

/// Each way a pin fails ends the start with [`StartError::Pin`], which
/// names the step and the error number, and whose text names the cause: a
/// kernel that refuses the ring, as under `kernel.io_uring_disabled`; a
/// kernel without io_uring; a table and an arena above the limit on locked
/// memory; and a linked install built without the page hold. The start
/// asked its arena's stage and no other, so the environment, whose probe
/// is the first to touch a device, was given no address: the scripted
/// function's command register reads as before the start. The arena was
/// unmapped once, the release ran to its end, the process's one environment
/// is unspent, no range is left pinned, and nothing was asked of the
/// supervisor.
///
/// The case rejects a start that warns and goes on: its log then holds the
/// environment's stage.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_pin_that_fails_ends_the_start_by_name_ahead_of_the_environment_s_stage() {
    run_in_scratch(REFUSED, CHILD, || {
        let at = |step, code| PinError { step, code };
        let ringless = |step, code| {
            let mut made = Made::new();
            made.ringless = Some(at(step, code));
            made
        };
        let (mut above, mut lacks) = (Made::new(), Made::new());
        above.refuse = Some((1, libc::ENOMEM));
        lacks.setter = Setter::Lacks;
        let rows = [
            (
                ringless(PinStep::Ring, libc::EPERM),
                at(PinStep::Ring, libc::EPERM),
                "kernel.io_uring_disabled",
            ),
            (
                ringless(PinStep::Ring, libc::ENOSYS),
                at(PinStep::Ring, libc::ENOSYS),
                "this kernel has no io_uring",
            ),
            (
                ringless(PinStep::Table, libc::ENOMEM),
                at(PinStep::Table, libc::ENOMEM),
                "the ring is above the limit on locked memory",
            ),
            (
                above,
                at(PinStep::Arena, libc::ENOMEM),
                "the arena is above the limit on locked memory",
            ),
            (
                lacks,
                at(PinStep::Library, libc::ENOSYS),
                "built without the EAL's page hold",
            ),
        ];
        for (made, refused, cause) in rows {
            let mut process = process_over(&made);
            let before = process.stages.pci.command();
            let (ended, log) = process.start::<()>(None, None, &admitting(), |_, _| {
                panic!("{refused:?}: the start reached its body")
            });
            let error = ended.body.expect_err("the pin refused");
            assert_eq!(error, StartError::Pin(refused));
            assert_eq!(error.stage(), Some(Stage::Arena), "{refused:?}");
            assert!(refused.to_string().contains(cause), "{refused}");
            // The line a start writes of its refusal prints the error as it reads.
            assert!(format!("{error:?}").contains(cause), "{error:?}");
            assert_eq!(ups(&log), [Stage::Arena], "{refused:?}");
            assert_eq!(downs(&log), [ReleaseStage::ArenaRelease], "{refused:?}");
            let ran = released(ended.release);
            assert_eq!(ran, [ReleaseStage::ArenaRelease], "{refused:?}");
            assert_eq!(process.stages.pci.command(), before, "{refused:?}");
            assert_eq!(process.unmaps(), 1, "{refused:?}");
            assert!(!process.latched(), "{refused:?}");
            assert_eq!(process.supervisor.requests(), 0, "{refused:?}");
            // The library holds no function of a ring that closed: it takes a page as an EAL with no hold does.
            let events = made.journal.events();
            let left = events
                .iter()
                .rev()
                .take_while(|event| **event != Event::End);
            assert_eq!(left.count(), 0, "{refused:?}: {events:?}");
            assert!(
                made.library.take(STARTED[0], LIBRARY_PAGE),
                "{refused:?}: a ring that closed left the library its hold"
            );
        }
    });
}

const PAGE_REFUSED: &str = concat!(
    "native::bringup_tests::pin_order::",
    "a_page_hold_refused_inside_the_environment_s_initialization_ends_the_start_by_that_name",
);

/// The page that is pinned and read behind the refused hold in the cases of an environment that comes back live and not ready, and the error a start then ends with. The pin refuses the hold of the library's first page, `STARTED[0]`, which so leaves no event; the library goes on with this one.
const PINNED_PAGE: (usize, usize) = (STARTED[1], LIBRARY_PAGE);
const PAGE_ERROR: PinError = PinError {
    step: PinStep::Page,
    code: libc::ENOMEM,
};

/// What a start left whose environment met a refused page hold.
struct PageRefused {
    release: Release<Refused>,
    /// The release stages the script was called for.
    asked: Vec<ReleaseStage>,
    /// The arena's range.
    arena: (usize, usize),
    /// The journal's events behind the arena's pin.
    rest: Vec<Event>,
    process: Process,
}

/// One start under `plant` whose environment meets a refused hold of the library's first page inside its initialization, goes on with [`PINNED_PAGE`] and comes back live and not ready: the start ends with [`PAGE_ERROR`] behind its environment's stage.
fn refused_page(plant: Option<Plant>) -> PageRefused {
    let mut made = Made::new();
    made.refuse = Some((2, libc::ENOMEM));
    let mut process = process_over(&made);
    let (ended, log) = process.start::<()>(None, plant, &admitting(), |_, _| {
        panic!("the start reached its body")
    });
    let error = ended.body.expect_err("the environment refused");
    assert_eq!(error, StartError::Environment(EnvError::Pin(PAGE_ERROR)));
    assert!(format!("{error:?}").contains("limit on locked memory"));
    assert_eq!(ups(&log), [Stage::Arena, Stage::Environment]);
    let events = made.journal.events();
    let [Event::Pin(base, extent), rest @ ..] = &events[..] else {
        panic!("{events:?}");
    };
    PageRefused {
        release: ended.release,
        asked: downs(&log),
        arena: (*base, *extent),
        rest: rest.to_vec(),
        process,
    }
}

/// The library fails a page whose hold the pin refused and can go on with
/// another, so an environment whose initialization met such a refusal and
/// returned 0 comes back live and not ready, and the start ends by the kept
/// name, the step `Page` with the ring's error number. The refused page's
/// frame was not read, and the page behind it was pinned and read. The
/// probe ran, so the release is the one of a start that attached no port:
/// the stop of the functions the environment was allowed is asked first,
/// the environment's finish stands behind that proof, and the ring this
/// start made ends behind the finish, ahead of the arena's unmap.
///
/// Where that stop gives no proof the release is held at it: the
/// environment is not finished, the ring stands with the library's page
/// and the arena's range pinned, and the arena stays mapped.
///
/// The case rejects a hold that drops the refusal, under which the start
/// comes up, and an environment that finalizes the library itself: the
/// release then asks no stop and its log holds the arena's release alone.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_page_hold_refused_inside_the_environment_s_initialization_ends_the_start_by_that_name() {
    run_in_scratch(PAGE_REFUSED, CHILD, || {
        let page = PINNED_PAGE;
        let ended_under = refused_page;
        let read = [Event::Pin(page.0, page.1), Event::Frame(page.0, page.1)];

        let PageRefused {
            release,
            asked,
            arena,
            rest,
            process,
        } = ended_under(None);
        let down = [
            ReleaseStage::PortStop,
            ReleaseStage::EnvironmentFinish,
            ReleaseStage::ArenaRelease,
        ];
        assert_eq!(asked, down, "the stop is asked ahead of the finish");
        assert_eq!(released(release), down);
        assert_eq!(rest, [read[0], read[1], Event::End], "{rest:?}");
        assert!(!pin::covers(page.0, page.1) && !pin::covers(arena.0, arena.1));
        assert_eq!(process.unmaps(), 1);

        let unproven = Plant::Refuse(ReleaseStage::PortStop);
        let PageRefused {
            release,
            asked,
            arena,
            rest,
            process,
        } = ended_under(Some(unproven));
        let held = release.expect_err("a stop with no proof holds the release");
        assert_eq!((held.stage, held.ran), (ReleaseStage::PortStop, vec![]));
        assert_eq!(asked, [ReleaseStage::PortStop]);
        assert_eq!(rest, read, "the ring stands: {rest:?}");
        assert!(pin::covers(page.0, page.1) && pin::covers(arena.0, arena.1));
        assert_eq!(process.unmaps(), 0);
    });
}

const DUE: &str = concat!(
    "native::bringup_tests::pin_order::",
    "a_watchdog_due_at_its_arm_holds_a_live_environment_that_is_not_ready_ahead_of_its_stop",
);

/// An environment that came back live and not ready, behind a page hold
/// the pin refused, has its release's teardown watchdog due from the release's
/// begin: the scripted clock reaches the deadline right behind the stamp by
/// which the release begins it, under one of two plants, with the expiry published and
/// with the worker left in its wait, so that only a read of the clock
/// finds the deadline. Under each plant the release is held at the
/// port's stop as expired with no stage run. One comparison holds six
/// values: that release; no ask of a claim's stop; the stop of the
/// functions the environment was allowed not called; no act of the
/// scripted card; one asking of the supervisor, by the watchdog; and no
/// unmap call. Beside them the environment is not finished, and the ring
/// stands with the library's page and the arena's range pinned. The case
/// ends that ring itself between its two starts, so the second meets the
/// refused hold in a ring of its own.
///
/// The case rejects a release that begins its watchdog's deadline and then that
/// stop with no read of the deadline: its script records the port's stop.
/// Under the crossed clock it rejects as well a release whose gate reads
/// the published expiry and not the clock.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_watchdog_due_at_its_arm_holds_a_live_environment_that_is_not_ready_ahead_of_its_stop() {
    run_in_scratch(DUE, CHILD, || {
        let page = PINNED_PAGE;
        let read = [Event::Pin(page.0, page.1), Event::Frame(page.0, page.1)];
        for plant in [Plant::DueAtArm, Plant::CrossAtArm] {
            let PageRefused {
                release,
                asked,
                arena,
                rest,
                process,
            } = refused_page(Some(plant));
            let held: Release<Refused> = Err(Held {
                stage: ReleaseStage::PortStop,
                cause: Cause::Expired,
                ran: Vec::new(),
            });
            let script = &process.script;
            assert_eq!(
                (
                    release,
                    script.counted.clears(),
                    script.allowed.get(),
                    script.card.acts(),
                    process.supervisor.requests(),
                    process.unmaps(),
                ),
                (held, 0, false, Vec::new(), 1, 0),
                "{plant:?}: the release, the asks of the claim's stop, whether the stop of the allowed functions was called, the card's acts, the askings and the unmap calls"
            );
            assert_eq!(asked, [], "{plant:?}: the script is called for no stage");
            assert_eq!(*script.stops.borrow(), [], "{plant:?}: no stop");
            assert_eq!(rest, read, "{plant:?}: the ring stands: {rest:?}");
            assert!(pin::covers(page.0, page.1) && pin::covers(arena.0, arena.1));
            assert_eq!(process.stages.armed, 1, "{plant:?}: one teardown watchdog");
            pin::end();
        }
    });
}

const STOOD: &str = concat!(
    "native::bringup_tests::pin_order::",
    "a_start_leaves_a_ring_that_stood_ahead_of_it_to_the_caller_that_made_it",
);

/// WHO LAID THE RING ENDS IT, at a start. A ring another caller of the
/// process made stands ahead of the start: the start's pin meets it, pins
/// the arena in it and is told it made none. The start runs to its end and
/// takes the arena's range out of the table ahead of the arena's unmap.
/// The ring stands behind it with the library's hold and the pages the
/// library keeps, for the caller that made it to end.
///
/// The case rejects a start that ends whatever ring stands by what its
/// first look at the posture showed: the journal then ends with the ring's
/// end.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_leaves_a_ring_that_stood_ahead_of_it_to_the_caller_that_made_it() {
    run_in_scratch(STOOD, CHILD, || {
        let made = Made::new();
        assert_eq!(made.install(), Ok(true), "another caller's ring");
        let ((base, extent), _) = run_to_its_end(&made);
        let events = made.journal.events();
        assert_eq!(made.journal.unpinned_reads(), [], "{events:?}");
        assert_eq!(events.last(), Some(&Event::Unpin(base, extent)));
        assert!(!events.contains(&Event::End), "{events:?}");
        assert!(made.library.hooks().is_some(), "the library keeps its hold");
        assert!(!pin::covers(base, extent));
        assert!(STARTED.iter().all(|at| pin::covers(*at, LIBRARY_PAGE)));
        pin::end();
        assert_eq!(made.journal.events().last(), Some(&Event::End));
    });
}

const ENDS: &str = concat!(
    "native::bringup_tests::pin_order::",
    "the_pin_outlasts_an_initialization_that_may_have_probed_and_ends_behind_one_that_made_no_call",
);

/// A start whose environment refuses its configuration made no native call:
/// its release ends the ring ahead of the arena's unmap. A start whose
/// environment's initialization failed may have probed, and neither that
/// failure nor the process's end proves a device's writes stopped: its
/// release takes the arena's range out of the table, since no device was
/// given a frame of it, and keeps the ring, so the pages the library mapped
/// stay pinned.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_pin_outlasts_an_initialization_that_may_have_probed_and_ends_behind_one_that_made_no_call() {
    run_in_scratch(ENDS, CHILD, || {
        let ended_by = |plant: Option<Plant>| {
            let made = Made::new();
            let mut process = process_over(&made);
            let fail = Some(Stage::Environment);
            let (ended, _) = process.start::<()>(fail, plant, &admitting(), |_, _| {
                panic!("the start reached its body")
            });
            let error = ended.body.expect_err("the environment refused");
            assert!(matches!(error, StartError::Environment(_)), "{error:?}");
            assert_eq!(released(ended.release), [ReleaseStage::ArenaRelease]);
            assert_eq!(process.unmaps(), 1);
            made.journal.events()
        };
        let unconfigured = ended_by(Some(Plant::Unconfigured));
        let [Event::Pin(base, extent), Event::End] = unconfigured[..] else {
            panic!("a refused configuration: {unconfigured:?}");
        };
        assert!(!pin::covers(base, extent));
        let probed = ended_by(None);
        let page = |at: usize| [Event::Pin(at, LIBRARY_PAGE), Event::Frame(at, LIBRARY_PAGE)];
        let [Event::Pin(base, extent), started @ .., out] = &probed[..] else {
            panic!("an initialization that failed: {probed:?}");
        };
        let (base, extent) = (*base, *extent);
        assert_eq!(*out, Event::Unpin(base, extent), "{probed:?}");
        assert_eq!(started, [page(STARTED[0]), page(STARTED[1])].concat());
        assert!(!pin::covers(base, extent));
        assert!(STARTED.iter().all(|at| pin::covers(*at, LIBRARY_PAGE)));
    });
}
