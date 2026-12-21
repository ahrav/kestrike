//! The non-holder's runs over the scripted native layer: each line's form in both forms of the withheld run, the
//! wait for a kill, the registration, and each refusal by its place.
//!
//! Each case binds a scripted controller (`connect_tests::bound`) and writes, into the fixture host's sysfs
//! directory of the bound function, the attributes the run reads ahead of its attach and the mark that a withheld
//! run's bound claim holds the function to. The driver stands on the counting seam over the scripted layer, so a
//! case reads both what the seam counted and what reached the layer below it.

use std::path::Path;
use std::time::Duration;

use super::super::super::attach_tests::CONFIG;
use super::super::super::connect_tests::{bound, reservation_calls};
use super::super::super::disk::{BoundClaim, attached};
use super::super::super::disk_tests::{Call, SCRIPT, Scripted, calls};
use super::super::super::native::Native;
use super::super::super::withheld::{Pending, StopCause};
use super::super::PATIENCE;
use super::found::Found;
use super::inputs::{End, Form};
use super::non_holder::{REGISTRATION, register, withheld};
use super::seam::{self, Counts, Seam};
use super::station::{Station, limits, scripted};
use crate::bind::authority_tests::{Placement, Setup};
use crate::bind::{INSTANCE_MARK, InstanceMark};
use crate::failover::restart::LocalSource;
use crate::native::{Environment, registration_tests};
use crate::storage::BufferArena;
use crate::storage::gate_fixture::arena;
use crate::storage::owner_fixture::TestPlatform;

/// The mark of the bound instance that each case's device entry carries and its host shows for the function.
const MARK: u64 = 0x5eed;

/// A bound scripted controller with the environment and the arena of one case.
struct Rig {
    setup: Setup,
    env: Environment,
    arena: BufferArena<TestPlatform>,
}

/// Binds a scripted controller at `bdf`, whose function shows in sysfs what `function` writes there and the mark.
fn rig(bdf: &str, function: impl FnOnce(&Path)) -> Rig {
    let setup = bound(bdf);
    function(&setup.host().pci(bdf));
    std::fs::write(
        setup.host().pci(bdf).join(INSTANCE_MARK),
        format!("{MARK}\n"),
    )
    .unwrap();
    Rig {
        setup,
        env: Environment::detached(),
        arena: arena(),
    }
}

impl Rig {
    fn station(&self) -> Station<'_, '_, '_> {
        Station {
            host: self.setup.host(),
            lock: &self.setup.lock,
            arena: &self.arena,
            registration: registration_tests::registered(&self.env, &self.arena),
            config: CONFIG,
            limits: limits(),
        }
    }

    /// What the fixture host's sysfs shows of the bound function.
    fn found(&self) -> Found {
        let entry = self.setup.lock.mappings().unwrap().nvme.unwrap();
        Found::read(&self.setup.host().pci(&entry.bdf))
    }

    /// The bound claim of the device entry the locked mappings file holds, whose bind recorded the mark the
    /// fixture host shows: what a withheld run's caller takes ahead of its environment.
    fn claim(&self) -> BoundClaim {
        let entry = self.setup.lock.mappings().unwrap().nvme.unwrap();
        BoundClaim::acquire(self.setup.host(), &entry, Some(InstanceMark::of(MARK))).unwrap()
    }
}

/// Writes the attributes of a function in `state` whose command register is `command` and whose first region
/// holds the words `cc` and `csts`.
fn function(dir: &Path, state: &str, command: u16, (cc, csts): (u32, u32)) {
    std::fs::write(dir.join("power_state"), format!("{state}\n")).unwrap();
    std::fs::write(dir.join("reset_method"), "pm\n").unwrap();
    let mut config = [0; 64];
    config[4..6].copy_from_slice(&command.to_le_bytes());
    std::fs::write(dir.join("config"), config).unwrap();
    let mut region = [0; 0x40];
    region[0x14..0x18].copy_from_slice(&cc.to_le_bytes());
    region[0x1c..0x20].copy_from_slice(&csts.to_le_bytes());
    std::fs::write(dir.join("resource0"), region).unwrap();
}

/// A function in D0 that decodes memory, whose controller the last user left enabled and ready.
fn left_enabled(dir: &Path) {
    function(dir, "D0", 0x0406, (0x0046_0001, 1));
}

/// The kinds of call a withheld run's seam bars, as the scripted layer logs them.
const BARRED: [Call; 7] = [
    Call::GetFeature,
    Call::SetFeature,
    Call::Register,
    Call::Report,
    Call::Acquire,
    Call::Submit,
    Call::LogPage,
];

/// Whether a barred call reached the scripted layer.
fn reached() -> bool {
    calls().iter().any(|call| BARRED.contains(call))
}

/// The lines every withheld run of a function `left_enabled` opens with, for the run word `word` at `bdf`.
fn opening(word: &str, bdf: &str) -> [String; 5] {
    [
        format!("non-holder run: {word} unix-ms 1700000000000"),
        format!(
            "non-holder identity: instance i-0123456789abcdef0 boot 6f2a9a1c-0000-4000-8000-000000000001 volume \
             vol-0123456789abcdef0 address {bdf} kind ebs pci 1d0f:8061"
        ),
        "non-holder found: power-state D0 reset-method pm command 0x0406 cc 0x00460001 csts 0x00000001 en 1 rdy 1"
            .to_owned(),
        "non-holder library: enabled-ahead yes; what the library read of the controller at its connect, and \
         whether it took the disable, are unseen: the pinned install compiles the library's debug lines out"
            .to_owned(),
        "non-holder attached: at-ms 100 serial vol0123456789abcdef0 namespace 1 controller 0x0021 model Amazon \
         Elastic Block Store"
            .to_owned(),
    ]
}

/// A `counts` line with every counted kind at zero.
fn zero_counts(at: u32, calls: u32) -> String {
    format!(
        "non-holder counts: at-ms {at} register 0 report 0 acquire 0 read 0 write 0 set-features 0 get-features 0 \
         log-page 0 refused 0 calls {calls}"
    )
}

/// Scripts the controller ID the bound controller's Identify data carries.
fn controller_id(id: u16) {
    SCRIPT.with_borrow_mut(|script| script.controller.as_mut().unwrap().cntlid = id);
}

/// NO-COMMAND-OF-ITS-OWN, FORMS: the pending form says exactly these lines, stops the pending handle and ends
/// detached, and no command of a barred kind reached the layer below the seam.
#[test]
fn the_pending_form_says_every_line_in_its_form_and_hands_the_library_no_command() {
    let bdf = "0000:d1:11.0";
    let rig = rig(bdf, left_enabled);
    controller_id(0x21);
    let (lines, ended) = scripted(
        |_| {},
        |console| {
            let mut park = || panic!("a stop run does not wait");
            let run = (Form::Pending, End::Stop);
            withheld::<Scripted>(
                rig.station(),
                &rig.found(),
                rig.claim(),
                run,
                PATIENCE,
                console,
                &mut park,
            )
        },
    );
    let mut expected = opening("pending-stop", bdf).to_vec();
    expected.extend([
        "non-holder checked: at-ms 200".to_owned(),
        zero_counts(300, 10),
        "non-holder unread: this form makes no driver, so it reads neither the witness nor the controller event"
            .to_owned(),
        "non-holder stop: at-ms 400 proven 1 cc 0x00000000 csts 0x00000000 reads 2".to_owned(),
        "non-holder detached: at-ms 500".to_owned(),
        zero_counts(600, 17),
        "non-holder verdict: passed".to_owned(),
    ]);
    assert_eq!(lines, expected);
    assert!(matches!(ended, Ok(Ok(()))));
    assert!(!reached(), "{:?}", calls());
    assert_eq!(seam::tally().judged(Counts::default()), Ok(()));
    assert!(!attached().contains(bdf));
}

fn no_wait() {
    panic!("a stop run does not wait");
}

/// FORMS: the driver form says the pending form's lines and, behind the check's counts, the conversion with the
/// native calls counted on both sides of it, the witness and what the driver recorded; it then stops the driver.
#[test]
fn the_driver_form_adds_the_conversion_the_witness_and_the_event_to_the_pending_form_s_lines() {
    let bdf = "0000:d1:12.0";
    let rig = rig(bdf, left_enabled);
    controller_id(0x21);
    let (lines, ended) = scripted(
        |_| {},
        |console| {
            let run = (Form::Driver, End::Stop);
            withheld::<Scripted>(
                rig.station(),
                &rig.found(),
                rig.claim(),
                run,
                PATIENCE,
                console,
                &mut no_wait,
            )
        },
    );
    let mut expected = opening("driver-stop", bdf).to_vec();
    expected.extend([
        "non-holder checked: at-ms 200".to_owned(),
        zero_counts(300, 10),
        "non-holder driver: made by the test-only conversion, native calls before 10 after 10"
            .to_owned(),
        "non-holder witness: accepted 0 staged 0 certified 0 strays 0 leased 1 stop none"
            .to_owned(),
        "non-holder event: event none timeouts 0 last none gone 0".to_owned(),
        "non-holder stop: at-ms 400 proven 1 cc 0x00000000 csts 0x00000000 reads 2".to_owned(),
        "non-holder detached: at-ms 500".to_owned(),
        zero_counts(600, 17),
        "non-holder verdict: passed".to_owned(),
    ]);
    assert_eq!(lines, expected);
    assert!(matches!(ended, Ok(Ok(()))));
    assert!(!reached(), "{:?}", calls());
    assert!(!attached().contains(bdf));
}

/// The conversion the driver form rests on hands the native layer nothing: the seam's tally and the scripted
/// layer's call log read the same on both sides of it.
#[test]
fn the_conversion_of_a_pending_handle_into_its_driver_makes_no_native_call() {
    let bdf = "0000:d1:13.0";
    let rig = rig(bdf, left_enabled);
    let Station {
        host,
        lock,
        mut registration,
        config,
        limits,
        ..
    } = rig.station();
    seam::open(Counts::default());
    let inventory = lock.mappings().unwrap();
    let mut pending = Pending::<Seam<Scripted>>::attach(
        host,
        lock,
        &mut registration,
        config,
        &inventory,
        (limits, rig.claim()),
    )
    .unwrap();
    registration.map().unwrap();
    registration.verify().unwrap();
    pending.check(&registration).unwrap();
    let (tally, logged) = (seam::tally(), calls());
    let mut disk = pending.into_disk();
    assert_eq!(
        seam::tally(),
        tally,
        "the seam counted no call across the conversion"
    );
    assert_eq!(
        calls(),
        logged,
        "no call reached the layer below across the conversion"
    );
    let witness = disk.witness();
    assert_eq!(
        (witness.accepted, witness.staged, witness.strays),
        (0, 0, 0)
    );
    assert_eq!(seam::tally(), tally, "the witness's read is no native call");
    super::super::stop(&mut disk);
    super::super::teardown(registration, disk);
    assert!(!attached().contains(bdf));
}

/// WAITS-FOR-A-KILL: in both forms a kill run says that it waits, with its process ID, behind the check and its
/// counts and ahead of any stop: at the wait the controller is attached and no disable was asked.
#[test]
fn a_kill_run_says_it_waits_with_the_controller_attached_and_no_stop_asked() {
    for (form, word, bdf) in [
        (Form::Pending, "pending-kill", "0000:d1:14.0"),
        (Form::Driver, "driver-kill", "0000:d1:15.0"),
    ] {
        let rig = rig(bdf, left_enabled);
        let mut waited = 0;
        let (lines, ended) = scripted(
            |_| {},
            |console| {
                let mut park = || {
                    waited += 1;
                    assert!(attached().contains(bdf), "{word}: attached at the wait");
                    assert!(
                        !calls().contains(&Call::Disconnect),
                        "{word}: no stop asked yet"
                    );
                };
                let run = (form, End::Kill);
                withheld::<Scripted>(
                    rig.station(),
                    &rig.found(),
                    rig.claim(),
                    run,
                    PATIENCE,
                    console,
                    &mut park,
                )
            },
        );
        assert_eq!(waited, 1, "{word}");
        assert_eq!(
            lines[0],
            format!("non-holder run: {word} unix-ms 1700000000000")
        );
        let waiting = lines
            .iter()
            .position(|line| line.starts_with("non-holder waiting:"));
        let waiting = waiting.unwrap_or_else(|| panic!("{word}: {lines:?}"));
        assert_eq!(
            lines[waiting],
            format!(
                "non-holder waiting: at-ms 400 pid {} attached behind the check; kill this process",
                std::process::id()
            )
        );
        let stop = lines
            .iter()
            .position(|line| line.starts_with("non-holder stop:"));
        assert!(
            stop.is_some_and(|stop| stop == waiting + 1),
            "{word}: {lines:?}"
        );
        let before = match form {
            Form::Pending => "non-holder unread:",
            Form::Driver => "non-holder event:",
        };
        assert!(lines[waiting - 1].starts_with(before), "{word}: {lines:?}");
        assert!(matches!(ended, Ok(Ok(()))), "{word}");
        assert!(
            !attached().contains(bdf),
            "{word}: the scripted run ends detached"
        );
    }
}

/// Hands the seam one call of each counted kind and returns their results. The pointers are null: a withheld
/// run's seam refuses each call ahead of the layer below, so none is read.
fn barred_calls() -> [i32; 8] {
    let (ns, qpair, ctrlr) = (
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        std::ptr::null_mut(),
    );
    let (payload, arg) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: the seam bars each of these kinds in this run, so it answers each call itself and passes no
    // pointer on.
    unsafe {
        [
            Seam::<Scripted>::reservation_register(
                ns,
                qpair,
                std::ptr::null_mut(),
                0,
                0,
                None,
                arg,
            ),
            Seam::<Scripted>::reservation_report(ns, qpair, payload, 640, None, arg),
            Seam::<Scripted>::reservation_acquire(ns, qpair, std::ptr::null_mut(), 0, 2, None, arg),
            Seam::<Scripted>::read(ns, qpair, payload, 0, 8, None, arg),
            Seam::<Scripted>::write(ns, qpair, payload, 0, 8, None, arg),
            Seam::<Scripted>::set_feature(ctrlr, 0x81, 1, payload, 16, None, arg),
            Seam::<Scripted>::get_feature(ctrlr, 0x81, 1, payload, 16, None, arg),
            Seam::<Scripted>::get_log_page(ctrlr, 0xd0, 1, payload, 4096, None, arg),
        ]
    }
}

/// NO-COMMAND-OF-ITS-OWN: a command of a barred kind is refused at the seam, where the driver would hand it to
/// the library, and never reaches the layer below; the run still stops and detaches, and its verdict fails on
/// each kind's count and on the refused calls.
#[test]
fn a_barred_command_is_refused_at_the_seam_and_fails_the_run_behind_its_detach() {
    let bdf = "0000:d1:16.0";
    let rig = rig(bdf, left_enabled);
    let (lines, ended) = scripted(
        |_| {},
        |console| {
            let mut park = || {
                let logged = calls().len();
                assert_eq!(barred_calls(), [-libc::EPERM; 8]);
                assert_eq!(
                    calls().len(),
                    logged,
                    "no barred call reached the layer below"
                );
            };
            let run = (Form::Pending, End::Kill);
            withheld::<Scripted>(
                rig.station(),
                &rig.found(),
                rig.claim(),
                run,
                PATIENCE,
                console,
                &mut park,
            )
        },
    );
    let why = "register 1 where the run makes 0, report 1 where the run makes 0, acquire 1 where the run makes 0, \
               read 1 where the run makes 0, write 1 where the run makes 0, set-features 1 where the run makes 0, \
               get-features 1 where the run makes 0, log-page 1 where the run makes 0, 8 calls refused at the seam";
    assert!(
        matches!(&ended, Ok(Err(failed)) if failed == why),
        "{:?}",
        ended.as_ref().ok()
    );
    let tail: Vec<&str> = lines[lines.len() - 4..]
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        tail,
        [
            "non-holder stop: at-ms 500 proven 1 cc 0x00000000 csts 0x00000000 reads 2",
            "non-holder detached: at-ms 600",
            "non-holder counts: at-ms 700 register 1 report 1 acquire 1 read 1 write 1 set-features 1 \
             get-features 1 log-page 1 refused 8 calls 25",
            &format!("non-holder verdict: failed: {why}"),
        ]
    );
    assert!(!reached(), "{:?}", calls());
    assert!(!attached().contains(bdf));
}

/// STOPS-BEFORE-IT-JUDGES: a stop that stays unproven says so with its cause, gives no verdict, and hands back
/// what it held with the registration, which still counts the controller's lease.
#[test]
fn a_stop_that_stays_unproven_says_its_cause_and_hands_its_custody_back() {
    let bdf = "0000:d1:17.0";
    let rig = rig(bdf, left_enabled);
    let (lines, ended) = scripted(
        |_| {},
        |console| {
            let run = (Form::Pending, End::Stop);
            withheld::<Scripted>(
                rig.station(),
                &rig.found(),
                rig.claim(),
                run,
                Duration::ZERO,
                console,
                &mut no_wait,
            )
        },
    );
    let Err(unstopped) = ended else {
        panic!("a stop with no patience stays unproven: {lines:?}");
    };
    assert_eq!(unstopped.held.cause, StopCause::Disable);
    assert_eq!(
        unstopped.registration.devices(),
        1,
        "the lease stays counted"
    );
    assert!(attached().contains(bdf), "the controller stays attached");
    let tail: Vec<&str> = lines[lines.len() - 2..]
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        tail,
        [
            "non-holder stop: at-ms 400 proven 0 unread cause: the controller's stop stayed unproven",
            &zero_counts(500, 11),
        ]
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.starts_with("non-holder verdict:"))
    );
    assert!(!calls().contains(&Call::Detach));
}

/// A function outside D0 is not mapped: the `found` line says why the bits are unread, the `library` line says
/// the enable bit is unread, and the run goes on to its attach.
#[test]
fn a_function_outside_d0_prints_why_its_bits_are_unread_and_the_run_goes_on() {
    let bdf = "0000:d1:18.0";
    let rig = rig(bdf, |dir| {
        function(dir, "D3hot", 0x0400, (u32::MAX, u32::MAX))
    });
    let (lines, ended) = scripted(
        |_| {},
        |console| {
            let run = (Form::Pending, End::Stop);
            withheld::<Scripted>(
                rig.station(),
                &rig.found(),
                rig.claim(),
                run,
                PATIENCE,
                console,
                &mut no_wait,
            )
        },
    );
    assert_eq!(
        lines[2],
        "non-holder found: power-state D3hot reset-method pm command - bits unread: the function stands in D3hot, \
         not in D0"
    );
    assert!(
        lines[3].starts_with("non-holder library: enabled-ahead unread; "),
        "{}",
        lines[3]
    );
    assert!(matches!(ended, Ok(Ok(()))));
    assert!(!attached().contains(bdf));
}

/// ONE-REGISTRATION: the registration says exactly these lines. The connect carries the pair's host identifier,
/// the driver hands the seam one Get Features and one Register of the pair's key and nothing else, and the run
/// ends detached behind the Register's end.
#[test]
fn the_registration_hands_the_library_one_get_features_and_one_register_of_its_key() {
    let bdf = "0000:d1:19.0";
    let rig = rig(bdf, left_enabled);
    controller_id(0x22);
    let own = rig.setup.lock.local().unwrap().pair();
    let (lines, judged) = scripted(
        |_| {},
        |console| register::<Scripted>(rig.station(), &rig.found(), &Placement, console),
    );
    let pair = "host 09090909090909090909090909090909 key 0x0000000100000001";
    let counts = |at: u32, calls: u32| {
        format!(
            "non-holder counts: at-ms {at} register 1 report 0 acquire 0 read 0 write 0 set-features 0 \
             get-features 1 log-page 0 refused 0 calls {calls}"
        )
    };
    let mut expected = opening("register", bdf).to_vec();
    expected[4] = format!(
        "non-holder attached: at-ms 100 serial vol0123456789abcdef0 namespace 1 controller 0x0022 model Amazon \
         Elastic Block Store {pair}"
    );
    expected.extend([
        "non-holder end: n 1 at-ms 300 op register block - status 0x0000 end success".to_owned(),
        counts(400, 21),
        "non-holder stop: at-ms 600 proven 1 cc 0x00000000 csts 0x00000000 reads 2".to_owned(),
        "non-holder detached: at-ms 700".to_owned(),
        counts(800, 28),
        format!(
            "non-holder left: {pair} as the Register's end shows; the run acquired nothing, read no Report and \
             wrote nothing to the medium"
        ),
        "non-holder verdict: passed".to_owned(),
    ]);
    assert_eq!(lines, expected);
    assert_eq!(judged, Ok(()));
    assert_eq!(seam::tally().judged(REGISTRATION), Ok(()));
    assert_eq!(reservation_calls(), [(Call::Register, 0)]);
    SCRIPT.with_borrow(|script| {
        assert_eq!(
            script.connected,
            Some((own.exhid.bytes(), bdf.to_owned())),
            "the connect's options carry the pair's host identifier"
        );
        assert!(
            script.set_host_ids.is_empty(),
            "the driver sets no identifier of its own"
        );
        assert!(script.media.is_empty(), "nothing was written");
        let keys = script.reservation_calls[0].4;
        assert_eq!(keys[..8], [0; 8], "no current key");
        assert_eq!(
            keys[8..],
            own.key.encode().to_le_bytes(),
            "the pair's key as the new key"
        );
    });
    let logged = calls();
    let count = |call| logged.iter().filter(|logged| **logged == call).count();
    assert_eq!((count(Call::GetFeature), count(Call::Submit)), (1, 1));
    assert!(!logged.iter().any(|call| {
        [Call::SetFeature, Call::Report, Call::Acquire, Call::LogPage].contains(call)
    }));
    assert!(!attached().contains(bdf));
}

/// A Register that ends in a reservation conflict prints its status, and the registration fails behind its
/// stop and its detach.
#[test]
fn a_register_that_ends_in_a_conflict_fails_the_registration_behind_its_detach() {
    let bdf = "0000:d1:1a.0";
    let rig = rig(bdf, left_enabled);
    SCRIPT.with_borrow_mut(|script| script.status.push_back(0x83 << 1));
    let (lines, judged) = scripted(
        |_| {},
        |console| register::<Scripted>(rig.station(), &rig.found(), &Placement, console),
    );
    assert!(lines.contains(
        &"non-holder end: n 1 at-ms 300 op register block - status 0x0106 end conflict".to_owned()
    ));
    assert_eq!(judged, Err("the Register ended in conflict".to_owned()));
    assert_eq!(
        lines.last().map(String::as_str),
        Some("non-holder verdict: failed: the Register ended in conflict")
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("non-holder detached:"))
    );
    assert!(!attached().contains(bdf));
}
