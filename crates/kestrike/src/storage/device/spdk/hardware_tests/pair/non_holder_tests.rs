//! The non-holder's runs over the scripted native layer: each line's form in both forms of the withheld run, the
//! wait for a kill, the registration, and each refusal by its place.
//!
//! Each case binds a scripted controller (`connect_tests::bound`) and writes, into the fixture host's sysfs
//! directory of the bound function, the attributes the run reads ahead of its attach and the mark that a withheld
//! run's bound claim holds the function to. The driver stands on the counting seam over the scripted layer, so a
//! case reads both what the seam counted and what reached the layer below it.

use std::cell::Cell;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use spdk_sys as sys;

use super::super::super::attach_tests::CONFIG;
use super::super::super::checks::IdentityPart;
use super::super::super::connect_tests::{bound, bound_as, reservation_calls};
use super::super::super::disk::{BoundClaim, SpdkAttachError, attached};
use super::super::super::disk_tests::{Call, SCRIPT, Script, Scripted, calls};
use super::super::super::native::Native;
use super::super::super::withheld::{Pending, StopCause};
use super::super::fence_premise::start_behind;
use super::super::{
    PATIENCE, entry_stands, held_to_entry, host_key, locked_as_read, masks, private_in, recorded,
    recorded_as, recorded_by,
};
use super::found::Found;
use super::holder_tests::{parked, slow_stop_poll};
use super::inputs::{End, Form, Run};
use super::non_holder::{REGISTRATION, ahead, dma, register, withheld};
use super::seam::{self, Counts, Seam};
use super::seam_tests::ignored;
use super::station::{Station, limits, scripted};
use crate::bind::authority_tests::{Placement, Setup};
use crate::bind::fixture::{OpenWatch, data_opened};
use crate::bind::{DeviceKind, INSTANCE_MARK, InstanceMark, NvmeBinding, OwnerLock};
use crate::failover::admission::AdmissionError;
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
    super::super::super::withheld_tests::record_mark(&setup.state, MARK);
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
const BARRED: [Call; 8] = [
    Call::GetFeature,
    Call::SetFeature,
    Call::Register,
    Call::Report,
    Call::Acquire,
    Call::Submit,
    Call::LogPage,
    Call::ChangedList,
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
        zero_counts(300, 11),
        "non-holder unread: this form makes no driver, so it reads neither the witness nor the controller event"
            .to_owned(),
        "non-holder stop: at-ms 400 proven 1 cc 0x00000000 csts 0x00000000 reads 2".to_owned(),
        "non-holder detached: at-ms 500".to_owned(),
        zero_counts(600, 18),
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
        zero_counts(300, 11),
        "non-holder driver: made by the test-only conversion, native calls before 11 after 11"
            .to_owned(),
        "non-holder witness: accepted 0 staged 0 certified 0 strays 0 leased 1 stop none"
            .to_owned(),
        "non-holder event: event none timeouts 0 last none gone 0".to_owned(),
        "non-holder stop: at-ms 400 proven 1 cc 0x00000000 csts 0x00000000 reads 2".to_owned(),
        "non-holder detached: at-ms 500".to_owned(),
        zero_counts(600, 18),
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

/// Hands the seam one call of each counted kind and returns their results. Each call carries what its contract
/// asks of a caller: handles the scripted layer treats as opaque, a payload of the call's length and a callback.
/// A withheld run's seam refuses each call ahead of the layer below; one that let a call through would hand
/// that layer nothing it cannot read, so the case would fail at its assertions.
fn barred_calls() -> [i32; 8] {
    let (ns, qpair, ctrlr) = (
        std::ptr::without_provenance_mut(0x1000),
        std::ptr::without_provenance_mut(0x2000),
        std::ptr::without_provenance_mut(0x3000),
    );
    let mut block = [0u8; 4096];
    let payload = block.as_mut_ptr().cast::<std::ffi::c_void>();
    let (mut register, mut acquire) = (
        sys::spdk_nvme_reservation_register_data::default(),
        sys::spdk_nvme_reservation_acquire_data::default(),
    );
    let done: sys::spdk_nvme_cmd_cb = Some(ignored);
    let arg = std::ptr::null_mut();
    // SAFETY: the handles are opaque to the scripted layer, each payload is live and writable for the length its
    // call names through the call, and the callback reads neither of its arguments.
    unsafe {
        [
            Seam::<Scripted>::reservation_register(ns, qpair, &mut register, 0, 0, done, arg),
            Seam::<Scripted>::reservation_report(ns, qpair, payload, 640, done, arg),
            Seam::<Scripted>::reservation_acquire(ns, qpair, &mut acquire, 0, 2, done, arg),
            Seam::<Scripted>::read(ns, qpair, payload, 0, 8, done, arg),
            Seam::<Scripted>::write(ns, qpair, payload, 0, 8, done, arg),
            Seam::<Scripted>::set_feature(ctrlr, 0x81, 1, payload, 16, done, arg),
            Seam::<Scripted>::get_feature(ctrlr, 0x81, 1, payload, 16, done, arg),
            Seam::<Scripted>::get_log_page(ctrlr, 0xd0, 1, payload, 4096, done, arg),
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
             get-features 1 log-page 1 refused 8 calls 26",
            &format!("non-holder verdict: failed: {why}"),
        ]
    );
    assert!(!reached(), "{:?}", calls());
    assert!(!attached().contains(bdf));
}

/// STOPS-BEFORE-IT-JUDGES: a stop that stays unproven says so with its cause and gives no verdict. It then says
/// that the process keeps the controller and its memory, and that on a host with no IOMMU the process is not
/// killed before the host is contained, and waits with both: at the wait the controller is attached and nothing
/// was detached. Only where the wait returns, as a scripted one does, does the run hand back what it held with
/// the registration, which still counts the controller's lease.
#[test]
fn a_stop_that_stays_unproven_says_its_cause_and_waits_with_its_custody() {
    let bdf = "0000:d1:17.0";
    let rig = rig(bdf, left_enabled);
    let mut waited = 0;
    let (lines, ended) = scripted(
        |_| {},
        |console| {
            let mut park = || {
                waited += 1;
                assert!(attached().contains(bdf), "attached at the wait");
                assert!(!calls().contains(&Call::Detach), "nothing detached");
            };
            let run = (Form::Pending, End::Stop);
            withheld::<Scripted>(
                rig.station(),
                &rig.found(),
                rig.claim(),
                run,
                Duration::ZERO,
                console,
                &mut park,
            )
        },
    );
    assert_eq!(waited, 1, "the run waits once, behind the unproven stop");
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
    let tail: Vec<&str> = lines[lines.len() - 3..]
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        tail,
        [
            "non-holder stop: at-ms 400 proven 0 unread cause: the controller's stop stayed unproven",
            &zero_counts(500, 12),
            &format!(
                "non-holder held: at-ms 600 pid {} the stop stayed unproven; this process keeps the controller \
                 and its memory and waits; on a host with no IOMMU do not kill it: contain the host first",
                std::process::id()
            ),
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
        counts(400, 22),
        "non-holder stop: at-ms 600 proven 1 cc 0x00000000 csts 0x00000000 reads 2".to_owned(),
        "non-holder detached: at-ms 700".to_owned(),
        counts(800, 29),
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

/// A Register the table refuses to submit fails the registration behind its stop and its detach, with the
/// refusal in the verdict and no line of a Register's end. The driver's request pool is exhausted for the run's
/// one submit to the I/O queue, which is the Register.
#[test]
fn a_register_the_table_refuses_fails_the_registration_behind_its_detach() {
    let bdf = "0000:d2:07.0";
    let rig = rig(bdf, left_enabled);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    let (lines, judged) = scripted(
        |_| {},
        |console| register::<Scripted>(rig.station(), &rig.found(), &Placement, console),
    );
    let refused = "the table refused the Register: Device(SubmitRefusal { reason: QueueFull, code: Some(12) })";
    assert_eq!(judged, Err(refused.to_owned()));
    assert_eq!(
        lines.last(),
        Some(&format!("non-holder verdict: failed: {refused}"))
    );
    assert!(
        !lines.iter().any(|line| line.starts_with("non-holder end:")),
        "{lines:?}"
    );
    let detached = (lines.iter()).position(|line| line.starts_with("non-holder detached:"));
    assert!(
        detached.is_some_and(|at| at + 1 < lines.len()),
        "the verdict stands behind the detach: {lines:?}"
    );
    assert_eq!(reservation_calls(), [(Call::Register, 0)]);
    assert!(!attached().contains(bdf));
}

/// A Register whose wait ended ahead of its terminal still prints its end. The device finishes nothing for the
/// Register's whole wait, so the run says the Register did not end; the stop's polls then deliver its end, which
/// prints as the Register's, and the run fails behind its detach.
#[test]
fn a_register_that_ends_behind_its_wait_still_prints_its_end() {
    let bdf = "0000:d1:1b.0";
    let rig = rig(bdf, left_enabled);
    SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 400]));
    let (lines, judged) = scripted(
        |reading| {
            if reading == 110 {
                SCRIPT.with_borrow_mut(|script| script.finished.clear());
            }
        },
        |console| register::<Scripted>(rig.station(), &rig.found(), &Placement, console),
    );
    assert_eq!(judged, Err("the Register did not end".to_owned()));
    let ends: Vec<&String> = (lines.iter())
        .filter(|line| line.starts_with("non-holder end:"))
        .collect();
    assert_eq!(ends.len(), 1, "{lines:?}");
    assert!(
        ends[0].starts_with("non-holder end: n 1 at-ms ")
            && ends[0].contains(" op register block - status "),
        "{ends:?}"
    );
    assert!(!attached().contains(bdf));
}

/// A state directory's records are held to the attach entry a run attaches as. The fixture's records are entry
/// 0's, whose key carries incarnation 1, so a run that attaches as entry 1 refuses them where it would
/// register entry 0's pair as its own.
#[test]
fn a_state_directory_s_records_are_held_to_the_attach_entry_of_the_run() {
    let rig = rig("0000:d1:1c.0", left_enabled);
    let record = rig.setup.lock.local().unwrap();
    assert_eq!(
        record.pair().key.incarnation().get(),
        1,
        "premise: the fixture's records are entry 0's"
    );
    assert_eq!(held_to_entry(&record, 0), Ok(()));
    assert_eq!(
        held_to_entry(&record, 1),
        Err(
            "the state directory's records carry key incarnation 1, and this run attaches as entry 1, whose key \
             incarnation is one above its number"
                .to_owned()
        )
    );
}

/// The records helper leaves a directory's standing records as they are, another attach entry's among them: the
/// production attach case shares the helper and attaches under the pair its directory records. The fixture's
/// records are entry 0's. Called for entry 1, the helper writes nothing over them and refuses nothing; the hold
/// to an entry is a pair's case's own (`recorded_as`), and refuses the directory behind the helper as ahead of it.
#[test]
fn the_records_helper_keeps_another_entry_s_records_and_the_hold_to_an_entry_is_the_pair_s_own() {
    let mut rig = rig("0000:d2:02.0", left_enabled);
    let host = rig.setup.host().clone();
    let standing = rig.setup.lock.local().unwrap().pair();
    recorded(&mut rig.setup.lock, &host, &Placement, 1);
    assert_eq!(
        rig.setup.lock.local().unwrap().pair(),
        standing,
        "the standing records are entry 0's still"
    );
    assert!(held_to_entry(&rig.setup.lock.local().unwrap(), 1).is_err());
}

/// A state directory of another attach entry, one whose records are of another volume or instance than the
/// run's, one that the records' step cannot hold to its entry, one with an entry that is a link to no file,
/// and each directory on a host whose instance and boot an attach would not take, is
/// refused ahead of the environment's start, of the request to the metadata service and of any write. The step
/// runs through `start_behind` as each case runs it, with stand-ins that count the connections to the metadata
/// service and the environment's starts. A refused row gives its words, calls neither stand-in and leaves
/// the directory as it stood: each entry's bytes, a link's own text, the two times a write moves and the inode
/// number, and the directory's own. Ahead of its run a row sets the times of each file and of the directory
/// back to a fixed past, so a file written anew with the bytes it held reads as written whatever the clock's
/// step. The rows in their order, each with the step it refuses:
///
/// - Entry 0 over entry 1's local record, then entry 1 over entry 0's, each with no host key and no
///   assignment. A step that holds the directory to its entry only behind the records helper connects once
///   and writes a host key and an assignment beside the other entry's record.
/// - Entry 1 over its own records, all standing: one connection, one start, nothing written. A step that
///   refuses every directory refuses this one.
/// - Entry 0 over entry 1's assignment, which verifies: with no local record, then beside entry 0's. A step
///   that holds the local record alone connects for both, and for the second starts an environment whose
///   attach then refuses.
/// - Entry 1's local record beside an assignment that does not verify under the directory's host key: that
///   same step connects and starts.
/// - A directory of mode 0750. A step that reads the local record first says that the record does not read,
///   where the directory fails the owner lock's rule.
/// - An `authority` file of other bytes. A step that goes on wherever no local record reads connects.
/// - No local record and no assignment: one connection and no result. A step that holds the entry with no
///   condition refuses each fresh directory. The connection's stand-in stops the step, as wherever no
///   `authority` file stands: the records helper then asks the service by a connection of its own.
/// - Entry 1 over records of its own key incarnation and of another volume than the owner lock's mappings
///   record: a local record and an assignment that agree, then that assignment with no local record. A step
///   that holds the directory to its entry alone, or the local record to the assignment alone, starts an
///   environment over the first, whose attach then refuses the volume. A step that holds the assignment only
///   beside a local record connects for the second.
/// - Entry 1 over a local record and an assignment of another instance than the host shows, then that
///   assignment with no local record. A step that holds the assignment's volume and not its instance starts
///   over the first. A step that holds the instance only beside a local record connects for the second.
/// - Entry 1 over a local record of another attachment beside the fixture's assignment, which names the
///   host's instance and the mapped volume. A step that holds the assignment to the host and the mappings,
///   and no local record to the assignment, starts an environment whose attach then refuses the record.
/// - Entry 1 over a local record of another volume, with no host key and no assignment. A step that holds a
///   local record only to an assignment that stands beside it connects, writes a host key and an assignment
///   of this run beside the record, and starts an environment whose attach then refuses the record.
/// - Entry 1 over a local record of another instance, then over one of another volume, each beside the
///   fixture's assignment, which names the host's instance and the mapped volume. A step that holds the
///   record's attachment to the assignment's, and not its instance or its volume, starts an environment over
///   each, whose attach then refuses the record.
/// - Entry 1 over its own local record and the host key, with no assignment. A step that refuses a record
///   with no assignment only where the record is of another binding connects, writes an assignment beside
///   the record and starts.
/// - Entry 1 with no local record beside the fixture's assignment, which is the run's own: one connection
///   and no result, the stand-in's end. A step that asks a local record of each directory that holds an
///   assignment refuses this one.
/// - An `assignment` that is a link to no file, with no local record. A step that asks whether the entry
///   stands by a lookup that follows the link takes the directory for one with no assignment and connects.
/// - A `host.key` that is a link to no file, with no assignment and no local record. A step that holds no
///   host key ahead of its connection connects, and its records helper then fails at the key.
/// - An `authority` that is a link to no file, beside the fixture's assignment. A step that takes a local
///   record it cannot read for an absent one connects.
/// - The fixture's own records on a host whose identity an attach would not take: a mount over the instance
///   ID's file, one over the boot ID's, no mount table to read, and a mount table the binder rejects. Each
///   ID's file still reads the recorded value, so a step that reads the two files and judges no mount
///   connects and starts over each. The words of these rows end with the read's reason, which names a path
///   of the fixture's host and is cut from the row.
/// - The host with a mount over the instance ID's file again, over a directory with no `assignment`, no
///   local record and no `host.key`. A step that reads the host's identity only beside an assignment
///   connects, and its records helper then refuses the host behind the connection.
#[test]
fn a_state_directory_of_another_attach_entry_is_refused_with_nothing_started_asked_or_written() {
    use crate::bind::authority_tests::{covering_tables, reject_mount_table, remove_mount_table};
    use crate::failover::assignment::Assignment;
    use crate::failover::assignment_tests::{HOST_KEY, sample};
    use crate::failover::record::{Binding, LocalRecord};
    use crate::failover::records::attachment_key;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::{fs, time::UNIX_EPOCH};
    // The entries of `state` and the directory itself.
    let entries = |state: &Path| {
        let listed = fs::read_dir(state).unwrap();
        let listed = listed.map(|entry| entry.unwrap().path());
        listed.chain([state.to_path_buf()])
    };
    // An entry as a run may not change it: the link's own text where it is a link, its bytes where they
    // read, the times of its last write and of its last change, and its inode number.
    let read = |path: std::path::PathBuf| {
        let meta = fs::symlink_metadata(&path).unwrap();
        let stamps = (
            meta.modified().unwrap(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.ino(),
        );
        let held = (fs::read_link(&path).ok(), fs::read(&path).ok());
        (path, (held, stamps))
    };
    let files =
        |state: &Path| -> std::collections::BTreeMap<_, _> { entries(state).map(read).collect() };
    // The times of each file of `state` and of the directory itself, set back to a fixed past. A link keeps
    // its own times: a link laid anew is another inode and moves the directory's.
    let aged = |state: &Path| {
        let past = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let times = fs::FileTimes::new().set_accessed(past).set_modified(past);
        for path in entries(state).filter(|path| !path.is_symlink()) {
            fs::File::open(path).unwrap().set_times(times).unwrap();
        }
    };
    // The fixture's directory with a local record of the entry `standing`, behind `edits`, each a file
    // written or, with no bytes, removed, and under the directory's mode `mode`.
    let laid = |standing: u32, mode: u32, edits: &[(&str, Option<&[u8]>)]| {
        let mut setup = Setup::new();
        let binding = setup.lock.local().unwrap().binding().clone();
        let key = attachment_key(standing).unwrap();
        let record = LocalRecord::fresh(binding, key, || Some([6; 16])).unwrap();
        setup.lock.persist_local(&record).unwrap();
        for (name, bytes) in edits {
            let path = setup.state.join(name);
            let edited = bytes.map_or_else(|| fs::remove_file(&path), |new| fs::write(&path, new));
            edited.unwrap();
        }
        fs::set_permissions(&setup.state, fs::Permissions::from_mode(mode)).unwrap();
        setup
    };
    // A run as `entry` over the directory of `setup`: its result, its metadata connections, its
    // environment's starts, and whether it left the directory as it stood.
    let run = |mut setup: Setup, entry: u32| {
        aged(&setup.state);
        let (before, host) = (files(&setup.state), setup.host().clone());
        let (asked, starts) = (Cell::new(0), Cell::new(0));
        // Whether the directory holds no `authority` entry, asked of the directory that the lock holds. A
        // lookup that fails by another cause than an absent entry fails the case here, in the words of that
        // cause, and reads as no fresh directory.
        let fresh = !entry_stands(setup.lock.directory(), "authority")
            .unwrap_or_else(|why| panic!("{why}"));
        let connect = || {
            asked.set(asked.get() + 1);
            if fresh {
                resume_unwind(Box::new(()));
            }
            Placement
        };
        let check = || recorded_as(&mut setup.lock, &host, entry, connect);
        let behind = || start_behind(check, || starts.set(starts.get() + 1)).map(drop);
        let behind = catch_unwind(AssertUnwindSafe(behind)).ok();
        let kept = files(&setup.state) == before;
        (behind, asked.get(), starts.get(), kept)
    };
    // A run as `entry` over the fixture's directory as `laid` lays it.
    let begun = |entry: u32, standing: u32, mode: u32, edits: &[(&str, Option<&[u8]>)]| {
        run(laid(standing, mode, edits), entry)
    };
    // A run as entry 1 over the fixture's directory behind `edits`, which remove the entry `name`, with that
    // entry laid again as a link to a file that does not stand.
    let hung = |name: &str, edits: &[(&str, Option<&[u8]>)]| {
        let setup = laid(1, 0o700, edits);
        symlink("absent", setup.state.join(name)).unwrap();
        run(setup, 1)
    };
    // A run as entry 1 over the fixture's directory behind `edits`, on the fixture's host as `cover` leaves
    // it, with the words of its refusal cut ahead of the read's reason.
    let covered = |edits: &[(&str, Option<&[u8]>)], cover: &dyn Fn(&Setup)| {
        let setup = laid(1, 0o700, edits);
        cover(&setup);
        let (behind, asked, starts, kept) = run(setup, 1);
        let cut = |words: String| words.split(": ").next().map(str::to_owned).unwrap();
        (behind.map(|ended| ended.map_err(cut)), asked, starts, kept)
    };
    let refused = |words: &str| (Some(Err(words.to_owned())), 0, 0, true);
    // The files of entry 1's local record and of an assignment signed under the fixture's host key, both of
    // `instance`, `volume` and `attachment`. The fixture's host shows `here`, its mappings record `VOLUME`,
    // and its own records name the two and `attach-1`.
    let records = |instance: &str, volume: &str, attachment: &str| {
        let [instance, volume, attachment] = [instance, volume, attachment].map(str::to_owned);
        let binding = Binding {
            instance: instance.clone(),
            volume: volume.clone(),
            attachment: attachment.clone(),
        };
        let record = LocalRecord::fresh(binding, attachment_key(1).unwrap(), || Some([6; 16]));
        let assignment = Assignment {
            instance,
            volume,
            attachment,
            ..sample()
        };
        let signed = assignment.sign(&HOST_KEY).unwrap();
        (record.unwrap().encode().unwrap(), signed)
    };
    let (here, there) = ("i-0123456789abcdef0", "i-0fffffffffffffff0");
    let elsewhere = "vol-0fffffffffffffff0";
    let (record_elsewhere, assigned_elsewhere) = records(here, elsewhere, "attach-1");
    let (record_there, assigned_there) = records(there, VOLUME, "attach-1");
    let (record_earlier, _) = records(here, VOLUME, "attach-0");
    // A run as entry 1 over an `authority` file of these bytes, or over none, and an `assignment` file of those.
    let over = |authority: Option<&[u8]>, assignment: &[u8]| {
        let edits = [("authority", authority), ("assignment", Some(assignment))];
        begun(1, 1, 0o700, &edits)
    };
    let alone = [
        ("authority", Some(&record_elsewhere[..])),
        ("host.key", None),
        ("assignment", None),
    ];
    let bare: [(&str, Option<&[u8]>); 2] = [("authority", None), ("assignment", None)];
    let keyless: [(&str, Option<&[u8]>); 3] = [
        ("authority", None),
        ("assignment", None),
        ("host.key", None),
    ];
    let [over_instance, over_boot] = covering_tables();
    let other_volume = refused(&format!(
        "the state directory's assignment names the volume {elsewhere}, and the owner lock's mappings record \
         the volume {VOLUME}"
    ));
    let other_instance = refused(&format!(
        "the state directory's assignment names the instance {there}, and this host is the instance {here}"
    ));
    let other = |carry: &str, held: u32, entry: u32| {
        refused(&format!(
            "the state directory's {carry} key incarnation {held}, and this run attaches as entry {entry}, \
             whose key incarnation is one above its number"
        ))
    };
    let unowned =
        refused("the state directory's assignment does not own its local record: Binding");
    let unshown = refused("the host shows no instance and boot as an attach reads them");
    assert_eq!(
        [
            begun(0, 1, 0o700, &[("host.key", None), ("assignment", None)]),
            begun(1, 0, 0o700, &[("host.key", None), ("assignment", None)]),
            begun(1, 1, 0o700, &[]),
            begun(0, 0, 0o700, &[("authority", None)]),
            begun(0, 0, 0o700, &[]),
            begun(1, 1, 0o700, &[("host.key", Some(&[0x24; 32]))]),
            begun(1, 1, 0o750, &[]),
            begun(1, 1, 0o700, &[("authority", Some(b"other"))]),
            begun(1, 1, 0o700, &[("authority", None), ("assignment", None)]),
            over(Some(&record_elsewhere), &assigned_elsewhere),
            over(None, &assigned_elsewhere),
            over(Some(&record_there), &assigned_there),
            over(None, &assigned_there),
            begun(1, 1, 0o700, &[("authority", Some(&record_earlier))]),
            begun(1, 1, 0o700, &alone),
            begun(1, 1, 0o700, &[("authority", Some(&record_there))]),
            begun(1, 1, 0o700, &[("authority", Some(&record_elsewhere))]),
            begun(1, 1, 0o700, &[("assignment", None)]),
            begun(1, 1, 0o700, &[("authority", None)]),
            hung("assignment", &bare),
            hung("host.key", &keyless),
            hung("authority", &[("authority", None)]),
            covered(&[], &|setup| setup.cover(&over_instance)),
            covered(&[], &|setup| setup.cover(&over_boot)),
            covered(&[], &remove_mount_table),
            covered(&[], &reject_mount_table),
            covered(&keyless, &|setup| setup.cover(&over_instance)),
        ],
        [
            other("records carry", 2, 0),
            other("records carry", 1, 1),
            (Some(Ok(())), 1, 1, true),
            other("assignment carries", 2, 0),
            other("assignment carries", 2, 0),
            refused("the state directory's assignment does not verify: Assignment(Tag)"),
            refused("not a 0700 state directory of this user outside /run: StateDirectory"),
            refused("the state directory's local record does not read: Invalid(Length)"),
            (None, 1, 0, true),
            other_volume.clone(),
            other_volume,
            other_instance.clone(),
            other_instance,
            unowned.clone(),
            refused("the state directory holds a local record and no assignment that owns it"),
            unowned.clone(),
            unowned,
            refused("the state directory holds a local record and no assignment that owns it"),
            (None, 1, 0, true),
            refused("the state directory's assignment does not verify: Assignment(Length)"),
            refused("the state directory's host key is no private file of 32 bytes of this user"),
            refused("the state directory's local record does not read: Unreadable"),
            unshown.clone(),
            unshown.clone(),
            unshown.clone(),
            unshown.clone(),
            unshown,
        ],
        "each run's result, its metadata connections, its environment's starts, and its directory kept"
    );
}

/// The records' step reads the local record once ahead of its connection, and that one reading serves its
/// three holds: whether a record stands, the entry its key carries, and the assignment's ownership of it.
/// The case counts the reads the step makes through its reader, the `local` that `recorded_by` is handed, over
/// the fixture's records, which are entry 1's: one read stands at the connection, and one more behind the
/// records helper, which reads no record there: the step itself reads anew behind the helper's return. The
/// counts observe reads through that reader alone: a step that asked its reader again for a later hold would
/// count more at the connection, and a step that read the lock itself for that hold would count the same.
/// The case therefore holds the ownership hold to the first reading by what that reading gave: the reader
/// gives a record of entry 1's key and of another instance, the directory keeps its own record and its
/// assignment, and the start is turned down as not owned, with no connection and one read. A step whose
/// ownership hold read the lock itself would judge the directory's record in place of the one its first
/// reading gave, find it owned and connect. A step that read the lock itself only to decide whether it makes
/// a hold, and made the hold on its first reading, would give those three values as well and let a record
/// pass with its ownership unjudged where that second reading failed; a step whose entry hold read the lock
/// would give them too, since both records carry entry 1's key. A watch on the directory's `authority` file,
/// which holds the lock's local record, turns both down. The premise holds that the watch sees the lock's
/// read of that record, here the case's own read that builds the foreign record, so that an unopened file
/// says that no such read was made. The observation holds that the file stays unopened over the step's call
/// alone: the reader gives its record from memory, so a step that reads the local record through its reader
/// alone opens the file at no time, and a step that reads the lock itself for any purpose ahead of its
/// connection opens it. A read that refuses for another reason than an absent record turns the start down
/// in the refusal's words with no connection, where a step that took each refusal for an absent record would
/// connect. A read that gives the record once and refuses from then on turns the start down behind the
/// connection: the hold behind the write takes no earlier reading.
#[test]
fn the_records_step_reads_the_local_record_once_ahead_of_its_connection() {
    use crate::failover::record::{LocalRecord, RecordError};
    use crate::failover::records::attachment_key;
    use crate::failover::restart::Local;
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let (reads, asked) = (Cell::new(0), Cell::new(None));
    let counted = |lock: &OwnerLock| {
        reads.set(reads.get() + 1);
        lock.local()
    };
    let connect = || {
        asked.set(Some(reads.get()));
        Placement
    };
    let ended = recorded_by(&mut setup.lock, &host, 1, connect, counted);
    assert_eq!(
        (ended, asked.get(), reads.get()),
        (Ok(()), Some(1), 2),
        "the step's end, its reads at the connection and its reads in all"
    );
    let authority = setup.state.join("authority");
    let watch = OpenWatch::on(&authority);
    let mut elsewhere = setup.lock.local().unwrap().binding().clone();
    assert!(
        watch.opened(),
        "premise: the watch sees the lock's read of its local record, so a `false` behind the step's call \
         says that the step did not read the lock itself"
    );
    elsewhere.instance = "i-0fffffffffffffff0".into();
    let foreign =
        LocalRecord::fresh(elsewhere, attachment_key(1).unwrap(), || Some([6; 16])).unwrap();
    reads.set(0);
    asked.set(None);
    let other = |_: &OwnerLock| {
        reads.set(reads.get() + 1);
        Ok(foreign.clone())
    };
    let connect = || {
        asked.set(Some(reads.get()));
        Placement
    };
    let watch = OpenWatch::on(&authority);
    let ended = recorded_by(&mut setup.lock, &host, 1, connect, other);
    let opened = watch.opened();
    let unowned = "the state directory's assignment does not own its local record: Binding";
    assert_eq!(
        (ended, asked.get(), reads.get(), opened),
        (Err(unowned.to_owned()), None, 1, false),
        "over a first reading of another instance: the step's end, its reads at the connection, its \
         reads in all, and whether its call opened the directory's `authority` file"
    );
    let unread =
        |refusal: Local| format!("the state directory's local record does not read: {refusal:?}");
    for refusal in [
        Local::Unreadable,
        Local::Invalid(RecordError::Torn),
        Local::Retained,
    ] {
        asked.set(None);
        let connect = || {
            asked.set(Some(0));
            Placement
        };
        let ended = recorded_by(&mut setup.lock, &host, 1, connect, |_| Err(refusal));
        assert_eq!((ended, asked.get()), (Err(unread(refusal)), None));
    }
    reads.set(0);
    let once = |lock: &OwnerLock| {
        reads.set(reads.get() + 1);
        lock.local().and_then(|record| match reads.get() {
            1 => Ok(record),
            _ => Err(Local::Unreadable),
        })
    };
    let connect = || {
        asked.set(Some(reads.get()));
        Placement
    };
    let ended = recorded_by(&mut setup.lock, &host, 1, connect, once);
    assert_eq!(
        (ended, asked.get(), reads.get()),
        (Err(unread(Local::Unreadable)), Some(1), 2)
    );
}

/// An entry whose lookup fails reads neither as standing nor as absent. The fixture's `assignment` stands and
/// a name the directory does not hold is absent. The case then fails the lookup at each of its two places, and
/// the answer to each is the failure in words. Ahead of an open: a name as long as the kernel's bound on a path
/// is one that the system call itself turns down, on every file system and by no file system's own limit on a
/// name. Behind the open: the lookup of `assignment` fails at its read of the entry that it opened, by the error
/// of a refused permission, and with the read let through again the entry stands as before. Neither failure is
/// an absence. A check that took each failed lookup for an absent entry would answer that nothing stands there,
/// one that took it for an entry that `assignment` stands, and one that gave one of the two errors on and took
/// the other for an absence would answer at the other that nothing stands there.
#[test]
fn an_entry_whose_lookup_fails_reads_neither_as_standing_nor_as_absent() {
    use crate::bind::{Opened, STAND_IN_READ};
    let setup = Setup::new();
    let held = setup.lock.directory();
    assert_eq!(entry_stands(held, "assignment"), Ok(true));
    assert_eq!(entry_stands(held, "absent"), Ok(false));
    let long = "n".repeat(usize::try_from(libc::PATH_MAX).unwrap());
    let bound = std::io::Error::from_raw_os_error(libc::ENAMETOOLONG);
    let words = format!("the state directory's entry `{long}` cannot be inspected: {bound}");
    assert_eq!(
        entry_stands(held, &long),
        Err(words),
        "a name as long as the kernel's bound on a path, which the system call turns down ahead of an open"
    );
    STAND_IN_READ.set(Some(Box::new(|operation, opened| {
        let named = matches!(opened, Opened::Named(name) if *name == OsStr::new("assignment"));
        (operation == "fstat" && named).then_some(libc::EACCES)
    })));
    let failed = entry_stands(held, "assignment");
    STAND_IN_READ.set(None);
    let refused = std::io::Error::from_raw_os_error(libc::EACCES);
    let words = format!("the state directory's entry `assignment` cannot be inspected: {refused}");
    assert_eq!(failed, Err(words));
    assert_eq!(
        entry_stands(held, "assignment"),
        Ok(true),
        "premise: the entry stood throughout, and the lookup alone failed"
    );
}

/// What a stand-in directory holds under the name `stand-in`, and no other directory of a case.
const STAND_IN: &str = "the stand-in at the name that the lock saved";

/// Moves the directory at `named`, the name an owner lock saved for its state directory, aside beside it, and
/// lays a directory of mode 0700 at that name, which holds its mark `stand-in` and nothing else.
fn moved_aside(named: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::rename(named, named.with_extension("aside")).unwrap();
    let mut stand_in = std::fs::DirBuilder::new();
    stand_in.mode(0o700).create(named).unwrap();
    std::fs::write(named.join("stand-in"), STAND_IN).unwrap();
}

/// What the directory at `path` holds: the names of its entries in their order, and the text of its entry
/// `stand-in` where it has one. A case reads the mark back at its end, so what it says of the stand-in it says
/// of the directory that stood at the saved name throughout, which nothing emptied, replaced or wrote into.
fn holds(path: &Path) -> (Vec<std::ffi::OsString>, Option<String>) {
    let listed = std::fs::read_dir(path).unwrap();
    let mut names: Vec<_> = listed.map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    (names, std::fs::read_to_string(path.join("stand-in")).ok())
}

/// What [`holds`] reads of a stand-in that stands as [`moved_aside`] laid it, with the entries `beside` its
/// mark.
fn stand_in_with(beside: &[&str]) -> (Vec<std::ffi::OsString>, Option<String>) {
    let mut names: Vec<_> = beside.iter().map(std::ffi::OsString::from).collect();
    names.push("stand-in".into());
    names.sort();
    (names, Some(STAND_IN.to_owned()))
}

/// The words of a caught panic, an owned text or a literal, and none where it carried neither.
fn words_of(failed: Box<dyn std::any::Any + Send>) -> Option<String> {
    let owned = failed.downcast::<String>().map(|words| *words);
    let words = owned.or_else(|failed| failed.downcast::<&str>().map(|words| (*words).to_owned()));
    words.ok()
}

/// The records' step looks into the directory that its lock holds. A run as entry 0 stands over a directory with
/// no local record and the fixture's assignment, which is entry 1's. Behind the step's read of the local record
/// the directory is moved aside, and a stand-in stands at the name the lock saved, with its mark alone. The step
/// finds the assignment in the held directory and turns the start down with no connection, in the words of the
/// lock's own check, which finds the held directory at its name no more, and the stand-in stands as it was laid.
/// A step that looked the saved name up would read the stand-in, find no assignment and no host key there, and
/// connect.
#[test]
fn the_records_step_finds_an_assignment_in_the_held_directory_behind_a_move_of_its_name() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let named = setup.lock.state_dir().to_path_buf();
    std::fs::remove_file(named.join("authority")).unwrap();
    let (asked, moved) = (Cell::new(0), Cell::new(false));
    let local = |lock: &OwnerLock| {
        let read = lock.local();
        if !moved.replace(true) {
            moved_aside(lock.state_dir());
        }
        read
    };
    let connect = || {
        asked.set(asked.get() + 1);
        Placement
    };
    let step = || recorded_by(&mut setup.lock, &host, 0, connect, local);
    let ended = catch_unwind(AssertUnwindSafe(step)).ok();
    assert!(
        moved.get(),
        "premise: the step read the local record, and the directory moved behind that read"
    );
    let unverified = "the state directory's assignment does not verify: StateDirectory";
    assert_eq!(
        (ended, asked.get(), holds(&named)),
        (Some(Err(unverified.to_owned())), 0, stand_in_with(&[])),
        "the step's end, its metadata connections, and what the directory at the saved name holds"
    );
}

/// The records' step holds a host key that stands alone to the directory that its lock holds. The held directory
/// holds no local record, no assignment, and a `host.key` of 31 bytes. Behind the step's read of the local
/// record the directory is moved aside, and a stand-in stands at the name the lock saved: in the first row with
/// its mark alone, in the second with a private key of 32 bytes beside it. In both rows the step refuses the
/// key of the held directory, with no connection made, and the stand-in stands as it was laid. A step that looked
/// the saved name up for a key finds none in the first row, and one that read the key by the saved name reads a
/// good one in the second: each goes on and connects.
#[test]
fn the_records_step_refuses_a_bad_host_key_in_the_held_directory_behind_a_move_of_its_name() {
    use std::os::unix::fs::OpenOptionsExt;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    for keyed in [false, true] {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        let named = setup.lock.state_dir().to_path_buf();
        for name in ["authority", "assignment"] {
            std::fs::remove_file(named.join(name)).unwrap();
        }
        std::fs::write(named.join("host.key"), [7u8; 31]).unwrap();
        let (asked, moved) = (Cell::new(0), Cell::new(false));
        let local = |lock: &OwnerLock| {
            let read = lock.local();
            if !moved.replace(true) {
                moved_aside(lock.state_dir());
                if keyed {
                    let mut private = std::fs::OpenOptions::new();
                    private.write(true).create_new(true).mode(0o600);
                    let mut key = private.open(lock.state_dir().join("host.key")).unwrap();
                    std::io::Write::write_all(&mut key, &[7u8; 32]).unwrap();
                }
            }
            read
        };
        let connect = || {
            asked.set(asked.get() + 1);
            Placement
        };
        let step = || recorded_by(&mut setup.lock, &host, 0, connect, local);
        let ended = catch_unwind(AssertUnwindSafe(step)).ok();
        assert!(
            moved.get(),
            "premise: the step read the local record, and the directory moved behind that read"
        );
        let refused = "the state directory's host key is no private file of 32 bytes of this user";
        let beside: &[&str] = if keyed { &["host.key"] } else { &[] };
        assert_eq!(
            (ended, asked.get(), holds(&named)),
            (Some(Err(refused.to_owned())), 0, stand_in_with(beside)),
            "a stand-in with a key of its own, {keyed}: the step's end, its metadata connections, and what \
             the directory at the saved name holds"
        );
    }
}

/// The records helper lays its records in the directory that its lock holds. The directory holds no local
/// record, no assignment and no host key. Behind the helper's check of the directory and ahead of its first
/// creation the directory is moved aside, and a stand-in stands at the name the lock saved, with its mark alone.
/// The helper creates the host key and the assignment in the held directory: the case reads the key back through
/// that directory as a private file of 32 bytes, and the assignment as one that verifies under that key and
/// carries the key incarnation of entry 1. The stand-in stands as it was laid. The fresh path then refuses a
/// directory that its name reaches no more, and the helper panics there in the words of that one refusal. A
/// helper that created by the saved name would write the key and the assignment into the stand-in.
#[test]
fn the_records_helper_lays_its_records_in_the_held_directory_behind_a_move_of_its_name() {
    use crate::failover::assignment::{ASSIGNMENT_BYTES, verify};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let named = setup.lock.state_dir().to_path_buf();
    for name in ["authority", "assignment", "host.key"] {
        std::fs::remove_file(named.join(name)).unwrap();
    }
    let checked = named.clone();
    let moved = crate::bind::ahead_of("directoryChecked", move || moved_aside(&checked));
    let helper = || recorded(&mut setup.lock, &host, &Placement, 1);
    let ended = catch_unwind(AssertUnwindSafe(helper));
    drop(moved);
    let held = setup.lock.directory();
    let owner = crate::bind::fixture::euid();
    let key = host_key(held, owner);
    let incarnation = key.as_ref().ok().and_then(|key| {
        let signed = private_in(held, "assignment", ASSIGNMENT_BYTES, owner).ok()?;
        let verified = verify(&signed, key).ok()?;
        Some(verified.fields().incarnation.get())
    });
    let refused =
        "the state directory's assignment is of this attach entry: Admission(StateDirectory)";
    assert_eq!(
        (
            holds(&named),
            key.is_ok(),
            incarnation,
            ended.err().and_then(words_of),
        ),
        (stand_in_with(&[]), true, Some(2), Some(refused.to_owned())),
        "what the directory at the saved name holds, the key and the key incarnation of the assignment as \
         read back through the held directory, and the words of the helper's end at the fresh path"
    );
}

/// The records helper signs under the host key of the directory that its lock holds, and under no other. The
/// held directory holds no local record, no assignment and a `host.key` of 31 bytes. Behind the helper's check
/// of the directory the directory is moved aside, and a stand-in stands at the name the lock saved, with a
/// private key of 32 bytes beside its mark. The helper refuses the key of the held directory in the words of
/// that refusal and lays no assignment there, and the stand-in stands as it was laid. A helper that read the
/// key by the saved name reads a good one, signs an assignment under it and lays that in the held directory.
#[test]
fn the_records_helper_refuses_a_bad_host_key_in_the_held_directory_behind_a_move_of_its_name() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let named = setup.lock.state_dir().to_path_buf();
    for name in ["authority", "assignment"] {
        std::fs::remove_file(named.join(name)).unwrap();
    }
    std::fs::write(named.join("host.key"), [7u8; 31]).unwrap();
    let checked = named.clone();
    let moved = crate::bind::ahead_of("directoryChecked", move || {
        moved_aside(&checked);
        crate::bind::authority_tests::private(&checked.join("host.key"), &[7u8; 32]);
    });
    let helper = || recorded(&mut setup.lock, &host, &Placement, 1);
    let ended = catch_unwind(AssertUnwindSafe(helper));
    drop(moved);
    let held = setup.lock.directory();
    let refused = "the state directory's host key is no private file of 32 bytes of this user";
    assert_eq!(
        (
            ended.err().and_then(words_of),
            entry_stands(held, "assignment"),
            holds(&named),
        ),
        (
            Some(refused.to_owned()),
            Ok(false),
            stand_in_with(&["host.key"]),
        ),
        "the words of the helper's end, whether the held directory holds an assignment, and what the \
         directory at the saved name holds"
    );
}

/// The key's reader of these cases takes a host key where the owner lock takes it, and nowhere else. The reader
/// ([`host_key`]) takes the entry by the held directory's descriptor and holds it to the rule for a private
/// file in words of its own; the lock reads the key through its own reader of a held directory, ahead of its
/// assignment (`OwnerLock::keyed_assignment`), and answers `HostKey` where it refuses the key. Each row lays the
/// `host.key` of an unmoved directory anew and asks both. The lock takes the first row's key and goes on to the
/// assignment, which does not verify under it, and refuses each other row's key: a mode that is not 0600, a
/// length that is not 32 bytes, and a link to a private key of 32 bytes. A reader whose rule left the lock's
/// gives another answer than the lock at the row where the two differ.
#[test]
fn the_key_reader_of_these_cases_takes_a_host_key_where_the_owner_lock_takes_it() {
    use std::os::unix::fs::PermissionsExt;
    let setup = Setup::new();
    let owner = crate::bind::fixture::euid();
    let key = setup.lock.state_dir().join("host.key");
    let asked = || {
        let lock = setup.lock.keyed_assignment().map(drop);
        (
            host_key(setup.lock.directory(), owner).is_ok(),
            lock != Err(AdmissionError::HostKey),
        )
    };
    let rows: [(&[u8], u32, bool); 5] = [
        (&[7; 32], 0o600, true),
        (&[7; 32], 0o640, false),
        (&[7; 32], 0o400, false),
        (&[7; 31], 0o600, false),
        (&[7; 33], 0o600, false),
    ];
    for (bytes, mode, taken) in rows {
        std::fs::remove_file(&key).unwrap();
        crate::bind::authority_tests::private(&key, bytes);
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(
            asked(),
            (taken, taken),
            "a key of {} bytes at mode {mode:o}: whether the reader takes it, and whether the lock does",
            bytes.len()
        );
    }
    std::fs::remove_file(&key).unwrap();
    let kept = key.with_extension("kept");
    crate::bind::authority_tests::private(&kept, &[7; 32]);
    std::os::unix::fs::symlink(&kept, &key).unwrap();
    assert_eq!(
        asked(),
        (false, false),
        "a link to a private key of 32 bytes: whether the reader takes it, and whether the lock does"
    );
}

/// The holder's case and the non-holder's case start their environment through their check alone. No device
/// runs either body here, so its text is read, from its file's one `#[test]` to the line that closes the case:
/// it names no `bound(`, `bound_to(`, `Environment::initialize` or `recorded(`, and it holds `start_behind(`,
/// `recorded_as(` and `started(` once each, in two statements that read as the check held here for it and
/// the start behind that check, white space apart and the comma that ends a call broken over lines. Ahead of
/// those statements stands no `Imds::connect(`, and in the non-holder's body `ahead(` and then `locked(`. A
/// body that kept `bound` ahead of its check, one that started its environment outside the two, one that took
/// its records' step or opened a metadata session ahead of its check, one whose check dropped the step's
/// refusal, and a non-holder that took its lock ahead of its bound claim would each pass the case above and
/// are refused here.
#[test]
fn the_pair_s_cases_start_their_environment_through_their_check_alone() {
    let holder = "let check = || recorded_as(&mut lock, &host, 0, || Imds::connect(60).unwrap());";
    let non_holder = "let check = || { locked_as_read(&lock, &read, None)?; if run == Run::Register { \
                      recorded_as(&mut lock, &host, 1, || Imds::connect(60).unwrap())?; } Ok(()) };";
    let start = "let behind = start_behind(check, || super::super::started(&mappings));";
    let flat = |text: &str| text.replace(char::is_whitespace, "").replace(",)", ")");
    for (side, file, check) in [
        ("holder", include_str!("holder.rs"), holder),
        ("non-holder", include_str!("non_holder.rs"), non_holder),
    ] {
        let body = file.rsplit_once("#[test]").map(|(_, behind)| behind);
        let body = body.and_then(|behind| behind.split_once("\n}\n"));
        let (body, _) = body.expect("the case, from its attribute to the line that closes it");
        for word in "bound( bound_to( Environment::initialize recorded(".split(' ') {
            assert!(!body.contains(word), "the {side}'s case names `{word}`");
        }
        for word in ["start_behind(", "recorded_as(", "started("] {
            assert_eq!(body.matches(word).count(), 1, "the {side}'s case: {word}");
        }
        let body = flat(body);
        let Some((before, _)) = body.split_once(&(flat(check) + &flat(start))) else {
            panic!("the {side}'s case does not hold `{check} {start}`");
        };
        let early = before.contains("Imds::connect(");
        assert!(!early, "the {side}'s case connects ahead of its check");
        let claimed = (before.find("ahead(")).is_some_and(|at| Some(at) < before.find("locked("));
        assert!(
            claimed || side == "holder",
            "the non-holder's case does not call `ahead(` ahead of `locked(`"
        );
    }
}

/// WAITS-FOR-A-KILL: a kill run whose verdict already failed at the wait does not wait. A barred command reaches
/// the seam behind the attach, at the clock reading of the `checked` line; the run says no `waiting` line, never
/// parks, and stops, detaches and fails as a stop run does.
#[test]
fn a_kill_run_that_already_failed_its_verdict_does_not_wait() {
    let bdf = "0000:d1:1d.0";
    let rig = rig(bdf, left_enabled);
    let mut waited = 0;
    let (lines, ended) = scripted(
        |reading| {
            if reading == 2 {
                assert_eq!(barred_calls(), [-libc::EPERM; 8]);
            }
        },
        |console| {
            let mut park = || waited += 1;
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
    assert_eq!(waited, 0, "{lines:?}");
    assert!(
        !lines
            .iter()
            .any(|line| line.starts_with("non-holder waiting:")),
        "{lines:?}"
    );
    assert!(matches!(&ended, Ok(Err(failed)) if failed.ends_with("8 calls refused at the seam")));
    assert!(
        lines
            .last()
            .is_some_and(|line| line.starts_with("non-holder verdict: failed: ")),
        "{lines:?}"
    );
    assert!(!reached(), "{:?}", calls());
    assert!(!attached().contains(bdf));
}

/// CLAIMS-BEFORE-IT-READS: a run that refuses ahead of its environment leaves the function's registers unopened.
/// A withheld run's entry carries no mark here, as an entry of mappings format 4 carries none, so its
/// claim refuses; a registration run's function shows another PCI pair than its entry records. Under the mark the
/// host shows, the withheld run claims and then reads, which the same watch sees.
#[test]
fn a_run_that_refuses_ahead_of_its_environment_leaves_the_function_unread() {
    let bdf = "0000:d1:1e.0";
    let rig = rig(bdf, left_enabled);
    let host = rig.setup.host();
    let entry = rig.setup.lock.mappings().unwrap().nvme.unwrap();
    let region = host.pci(bdf).join("resource0");
    let pending = Run::Withheld(Form::Pending, End::Stop);
    let mut refused = None;
    let opened = data_opened(&region, || {
        refused = ahead(host, &entry, pending, None).err();
    });
    assert!(
        matches!(
            refused,
            Some(SpdkAttachError::Identity(IdentityPart::Unmarked))
        ),
        "{refused:?}"
    );
    assert!(!opened, "a refused claim leaves the registers unopened");
    let other = NvmeBinding {
        pci: (entry.pci.0, entry.pci.1 ^ 1),
        ..entry.clone()
    };
    let opened = data_opened(&region, || {
        refused = ahead(host, &other, Run::Register, None).err();
    });
    assert!(
        matches!(
            &refused,
            Some(SpdkAttachError::Identity(IdentityPart::Pci { read })) if *read == Some(entry.pci)
        ),
        "{refused:?}"
    );
    assert!(!opened, "another PCI pair leaves the registers unopened");
    let mut taken = None;
    let opened = data_opened(&region, || {
        taken = ahead(host, &entry, pending, Some(InstanceMark::of(MARK))).ok();
    });
    let (claim, found) = taken.expect("the claim under the mark the host shows");
    assert!(
        claim.is_some() && opened,
        "premise: a claimed run reads the registers, and the watch sees the read"
    );
    assert_eq!(found.enabled(masks().0), Some(true));
}

/// CLAIMS-BEFORE-IT-READS: a record whose kind and pair are no reservation device's leaves the function unopened,
/// though the host shows the recorded pair at the address: the mappings file's format admits any pair. One record
/// names a pair the identity table holds no row for; the other names the kind `hdd` over the controller's own
/// pair, a row whose ownership mechanism is single reach. For neither does the registration run, or a withheld
/// run behind its claim, open the configuration space or the first region.
#[test]
fn a_record_of_no_reservation_device_leaves_the_function_unopened() {
    let bdf = "0000:d2:04.0";
    let rig = rig(bdf, left_enabled);
    let host = rig.setup.host();
    let entry = rig.setup.lock.mappings().unwrap().nvme.unwrap();
    let function = host.pci(bdf);
    let shows = |pci: (u16, u16)| {
        std::fs::write(function.join("device"), format!("{:#06x}\n", pci.1)).unwrap();
        assert_eq!(
            host.pci_id(bdf),
            Some(pci),
            "premise: the host shows the pair"
        );
    };
    let unrowed = NvmeBinding {
        pci: (entry.pci.0, entry.pci.1 ^ 1),
        ..entry.clone()
    };
    let single = NvmeBinding {
        kind: crate::bind::DeviceKind::Hdd,
        ..entry.clone()
    };
    let runs = [Run::Register, Run::Withheld(Form::Pending, End::Stop)];
    let files = ["config", "resource0"];
    for (record, row) in [(&unrowed, false), (&single, true)] {
        shows(record.pci);
        for (run, file) in runs.iter().flat_map(|run| files.map(|file| (*run, file))) {
            let mut refused = None;
            let opened = data_opened(&function.join(file), || {
                refused = ahead(host, record, run, Some(InstanceMark::of(MARK))).err();
            });
            // The identity table refuses a pair with no row; a row of another ownership mechanism refuses as the
            // withheld attach refuses it.
            let named = match &refused {
                Some(SpdkAttachError::Identity(IdentityPart::Row)) => !row,
                Some(SpdkAttachError::Authority(AdmissionError::Binding)) => row,
                _ => false,
            };
            assert!(named, "{run:?} over {record:?}: {refused:?}");
            assert!(!opened, "{run:?} over {record:?} opened {file}");
        }
    }
    shows(entry.pci);
    let opened = data_opened(&function.join("config"), || {
        ahead(host, &entry, Run::Register, None).expect("a reservation device's record");
    });
    assert!(
        opened,
        "premise: the watch sees the read of a reservation device"
    );
}

/// The mappings a case read ahead of its owner lock are held to the ones the lock reads: a claim and a read of
/// the function come from the first, the environment's address, the records and the attach from the second.
/// Mappings that name another address than the lock's refuse the case.
#[test]
fn mappings_read_ahead_of_the_lock_are_held_to_the_ones_the_lock_reads() {
    let rig = rig("0000:d1:1f.0", left_enabled);
    let locked = rig.setup.lock.mappings().unwrap();
    assert_eq!(locked_as_read(&rig.setup.lock, &locked, None), Ok(()));
    let mut other = locked.clone();
    other.nvme.as_mut().unwrap().bdf = "0000:d1:00.0".to_owned();
    assert_eq!(
        locked_as_read(&rig.setup.lock, &other, None),
        Err(
            "the mappings KESTRIKE_MAPPINGS names are not the ones the owner lock holds: the variable names the \
             state directory's own mappings file, and nothing changes it between the two reads"
                .to_owned()
        )
    );
}

/// The volume of the binder's sample record, which each rig's locked mappings hold.
const VOLUME: &str = "vol-0123456789abcdef0";

/// The reason a case that was handed a volume ends with, where its locked mappings do not record that volume on
/// a row whose serial is the volume ID.
const UNRECORDED: &str = "the mappings the owner lock holds do not record the volume KESTRIKE_FIS_EXPECTED_VOLUME \
                          names on a kind and PCI pair whose serial is the volume ID: a fault case runs on the \
                          volume its start handed it and on no other device";

/// The identity row of an `ebs` volume on the EBS controller, whose serial is the volume ID.
const EBS: (DeviceKind, (u16, u16)) = (DeviceKind::Ebs, (0x1d0f, 0x8061));

/// The identity row of an `hdd` volume on the EBS controller, whose serial is the volume ID.
const HDD: (DeviceKind, (u16, u16)) = (DeviceKind::Hdd, (0x1d0f, 0x8061));

/// The identity row of a local NVMe device, whose serial the operator states.
const LOCAL: (DeviceKind, (u16, u16)) = (DeviceKind::Nvme, (0x1d0f, 0xcd01));

/// The identity row of a local `hdd` device, whose serial the operator states.
const LOCAL_HDD: (DeviceKind, (u16, u16)) = (DeviceKind::Hdd, (0x1d0f, 0xcd02));

/// A handed volume passes only where the mappings the owner lock holds record it on a row whose serial is the
/// volume ID. Over the `ebs` record on the EBS controller the record's own volume passes; another volume, an
/// empty value, and the record's volume with a byte behind it that is no UTF-8, are refused with the reason of
/// their own. The `hdd` record on the same controller stands on a volume-ID row as well and passes its own
/// volume, which a check that admits the kind `ebs` alone refuses. Mappings that record an ENI and no NVMe
/// entry are refused the sample volume with the same reason. A check that takes an empty handed value as no
/// expectation passes the empty row, and a check that passes where no NVMe entry stands passes the last.
#[test]
fn a_handed_volume_passes_only_where_the_locked_mappings_record_it_on_a_volume_id_row() {
    let rig = rig("0000:d3:00.0", left_enabled);
    let read = rig.setup.lock.mappings().unwrap();
    let entry = read.nvme.as_ref().unwrap();
    assert_eq!(
        (entry.volume.as_str(), (entry.kind, entry.pci)),
        (VOLUME, EBS),
        "premise: the rig's record is the sample volume on the EBS controller"
    );
    let undecodable = [VOLUME.as_bytes(), &[0xff]].concat();
    let rows: [(&OsStr, Result<(), String>); 4] = [
        (
            OsStr::new("vol-0fedcba9876543210"),
            Err(UNRECORDED.to_owned()),
        ),
        (OsStr::new(VOLUME), Ok(())),
        (OsStr::new(""), Err(UNRECORDED.to_owned())),
        (OsStr::from_bytes(&undecodable), Err(UNRECORDED.to_owned())),
    ];
    for (handed, answer) in rows {
        assert_eq!(
            locked_as_read(&rig.setup.lock, &read, Some(handed)),
            answer,
            "{handed:?}"
        );
    }
    let volume = bound_as("0000:d3:05.0", Some(false), Some(HDD));
    let read = volume.lock.mappings().unwrap();
    let entry = read.nvme.as_ref().unwrap();
    assert_eq!(
        (entry.volume.as_str(), (entry.kind, entry.pci)),
        (VOLUME, HDD),
        "premise: the `hdd` record is the sample volume on the EBS controller"
    );
    assert_eq!(
        locked_as_read(&volume.lock, &read, Some(OsStr::new(VOLUME))),
        Ok(()),
        "{HDD:?}"
    );
    let bare = bound_as("0000:d3:07.0", Some(false), None);
    let mut mappings = bare.lock.mappings().unwrap();
    mappings.nvme = None;
    mappings.eni = Some(crate::bind::mappings_tests::eni(1));
    mappings.write(&bare.state.join("mappings")).unwrap();
    let read = bare.lock.mappings().unwrap();
    assert!(
        read.nvme.is_none() && read.eni.is_some(),
        "premise: the lock reads an ENI and no NVMe entry"
    );
    assert_eq!(
        locked_as_read(&bare.lock, &read, Some(OsStr::new(VOLUME))),
        Err(UNRECORDED.to_owned()),
        "mappings with no NVMe entry"
    );
}

/// A record that carries the handed volume as its name on a row whose serial the operator states is refused
/// with the same reason, so the volume alone does not pass it: a local NVMe device's record and a local `hdd`
/// device's record alike. A check that refuses the kind `nvme` alone passes the second.
#[test]
fn a_handed_volume_recorded_on_a_stated_serial_row_is_refused() {
    for (bdf, row) in [("0000:d3:01.0", LOCAL), ("0000:d3:06.0", LOCAL_HDD)] {
        let setup = bound_as(bdf, Some(false), Some(row));
        let read = setup.lock.mappings().unwrap();
        let entry = read.nvme.as_ref().unwrap();
        assert_eq!(
            (entry.volume.as_str(), (entry.kind, entry.pci)),
            (VOLUME, row),
            "premise: the local device's record names the handed volume"
        );
        assert_eq!(
            locked_as_read(&setup.lock, &read, Some(OsStr::new(VOLUME))),
            Err(UNRECORDED.to_owned()),
            "{row:?}"
        );
    }
}

/// A case that is handed no volume holds its two reads equal and nothing more: it passes over the `ebs` record
/// and over a local device's record alike.
#[test]
fn a_case_handed_no_volume_passes_over_a_volume_and_over_a_local_device() {
    let rig = rig("0000:d3:02.0", left_enabled);
    let local = bound_as("0000:d3:03.0", Some(false), Some(LOCAL));
    for (lock, row) in [(&rig.setup.lock, EBS), (&local.lock, LOCAL)] {
        let read = lock.mappings().unwrap();
        let entry = read.nvme.as_ref().unwrap();
        assert_eq!((entry.kind, entry.pci), row, "premise: the record's row");
        assert_eq!(locked_as_read(lock, &read, None), Ok(()), "{row:?}");
    }
}

/// Mappings that differ across the lock are refused with their own reason whatever volume was handed: here the
/// locked record's volume is handed, and the read ahead of the lock names another volume.
#[test]
fn mappings_that_differ_across_the_lock_are_refused_ahead_of_the_handed_volume() {
    let rig = rig("0000:d3:04.0", left_enabled);
    let locked = rig.setup.lock.mappings().unwrap();
    assert_eq!(locked.nvme.as_ref().unwrap().volume, VOLUME);
    let mut other = locked.clone();
    other.nvme.as_mut().unwrap().volume = "vol-0fedcba9876543210".to_owned();
    assert_eq!(
        locked_as_read(&rig.setup.lock, &other, Some(OsStr::new(VOLUME))),
        Err(
            "the mappings KESTRIKE_MAPPINGS names are not the ones the owner lock holds: the variable names the \
             state directory's own mappings file, and nothing changes it between the two reads"
                .to_owned()
        )
    );
}

/// A kill run registers its arena only under an IOMMU: its process dies with its controller enabled, which in
/// no-IOMMU mode leaves the controller's DMA unproven. Every run that stops its controller keeps the no-IOMMU
/// posture of the other volume cases.
#[test]
fn a_kill_run_registers_only_under_an_iommu() {
    for form in [Form::Pending, Form::Driver] {
        assert!(!dma(Run::Withheld(form, End::Kill)).allow_no_iommu);
        assert!(dma(Run::Withheld(form, End::Stop)).allow_no_iommu);
    }
    assert!(dma(Run::Register).allow_no_iommu);
}

type Attaching = fn(&Rig, Station<'_, '_, '_>, &mut super::station::Console<'_>);

fn kept(
    bdf: &'static str,
    (timeout_admin_us, script): (u64, fn(&mut Script)),
    run: Attaching,
) -> Result<(String, bool), String> {
    parked(move || {
        let rig = rig(bdf, left_enabled);
        SCRIPT.with_borrow_mut(script);
        let config = super::super::super::disk::SpdkConfig {
            timeout_admin_us,
            ..CONFIG
        };
        let station = Station {
            config,
            ..rig.station()
        };
        scripted(|_| {}, |console| run(&rig, station, console));
    })
}

fn stopping(rig: &Rig, station: Station<'_, '_, '_>, console: &mut super::station::Console<'_>) {
    let mut park = || panic!("a stop run does not wait");
    let run = (Form::Pending, End::Stop);
    let (found, claim) = (rig.found(), rig.claim());
    drop(withheld::<Scripted>(
        station, &found, claim, run, PATIENCE, console, &mut park,
    ));
}

fn registering(rig: &Rig, station: Station<'_, '_, '_>, console: &mut super::station::Console<'_>) {
    drop(register::<Scripted>(
        station,
        &rig.found(),
        &Placement,
        console,
    ));
}

#[test]
fn a_withheld_run_and_a_registration_whose_attach_keeps_its_controller_park_with_its_custody() {
    crate::storage::device::isolated(
        "storage::device::spdk::hardware_tests::pair::non_holder_tests::a_withheld_run_and_a_registration_whose_attach_keeps_its_controller_park_with_its_custody",
        || {
            let capture = SpdkAttachError::Capture;
            let unproven: (u64, fn(&mut Script)) = (1, |script| {
                script.namespace_data = None;
                script.registers.extend([masks(); 4096]);
            });
            let admin = 30 * CONFIG.timeout_admin_us;
            let undetached: (u64, fn(&mut Script)) = (admin, |script| {
                script.namespace_data = None;
                script.detach.push_back(-libc::ENOMEM);
            });
            let released: (u64, fn(&mut Script)) = (admin, |script| script.namespace_data = None);
            let scripts = [
                (unproven, Some(("with its stop unproven", false))),
                (undetached, Some(("behind a refused detach", true))),
                (released, None),
            ];
            let runs: [(Attaching, &str, [&str; 3]); 2] = [
                (
                    stopping,
                    "the withheld attach",
                    ["0000:d1:1f.1", "0000:d1:1e.1", "0000:d1:1e.3"],
                ),
                (
                    registering,
                    "the registration's attach",
                    ["0000:d1:1f.2", "0000:d1:1e.2", "0000:d1:1e.4"],
                ),
            ];
            for (run, attach, bdfs) in runs {
                for ((script, keeps), bdf) in scripts.into_iter().zip(bdfs) {
                    let expected = match keeps {
                        Some((how, detached)) => Ok((
                            format!(
                                "attach: {capture}\nkestrike: the refused attach kept the controller attached {how}"
                            ),
                            detached,
                        )),
                        None => Err(format!("{attach} refused: {capture}")),
                    };
                    assert_eq!(kept(bdf, script, run), expected, "{bdf}");
                    assert_eq!(attached().contains(bdf), keeps.is_some(), "{bdf}");
                }
            }
        },
    );
}

#[test]
fn a_step_that_fails_behind_the_registration_s_attach_ends_its_driver_through_the_proven_stop() {
    crate::storage::device::isolated(
        "storage::device::spdk::hardware_tests::pair::non_holder_tests::a_step_that_fails_behind_the_registration_s_attach_ends_its_driver_through_the_proven_stop",
        || {
            const BDF: &str = "0000:d1:1e.5";
            let unverified: Attaching = |rig, station, console| {
                let registration = registration_tests::mistranslated(&rig.env, &rig.arena);
                let station = Station {
                    registration,
                    ..station
                };
                registering(rig, station, console);
            };
            let Err(unwound) = kept(BDF, (CONFIG.timeout_admin_us, |_| {}), unverified) else {
                panic!("the run parked behind a stop that the script proves");
            };
            assert!(
                !attached().contains(BDF),
                "the stop detached the controller"
            );
            assert!(
                unwound.starts_with("the registration's driver did not turn ready: Verify(")
                    && unwound.ends_with("; its stop: Ok(())"),
                "{unwound}"
            );
        },
    );
}

#[test]
fn a_registration_whose_table_stays_unquiesced_parks_with_its_custody() {
    crate::storage::device::isolated(
        "storage::device::spdk::hardware_tests::pair::non_holder_tests::a_registration_whose_table_stays_unquiesced_parks_with_its_custody",
        || {
            const BDF: &str = "0000:d1:1e.6";
            let stalled: (u64, fn(&mut Script)) = (CONFIG.timeout_admin_us, |script| {
                script.finished.extend([0; 4096]);
                script.registers.extend([masks(); 4096]);
            });
            let notice = "the registration's table stayed unquiesced: Draining { outstanding: 1 }";
            assert_eq!(
                kept(BDF, stalled, registering),
                Ok((notice.to_owned(), false))
            );
            assert!(attached().contains(BDF));
        },
    );
}

#[test]
fn a_registration_whose_stop_stays_unproven_behind_a_quiesced_table_parks_with_its_custody() {
    crate::storage::device::isolated(
        "storage::device::spdk::hardware_tests::pair::non_holder_tests::a_registration_whose_stop_stays_unproven_behind_a_quiesced_table_parks_with_its_custody",
        || {
            const BDF: &str = "0000:d2:0c.0";
            let slow: (u64, fn(&mut Script)) = (CONFIG.timeout_admin_us, |script| {
                script.polling = Some(Box::new(slow_stop_poll));
                script.registers.extend([masks(); 4096]);
            });
            let notice = "the controller's stop stayed unproven";
            assert_eq!(kept(BDF, slow, registering), Ok((notice.to_owned(), false)));
            assert!(attached().contains(BDF));
        },
    );
}

#[test]
fn a_step_that_fails_behind_the_withheld_attach_fails_the_run_behind_its_stop_and_its_detach() {
    let bdf = "0000:d2:0a.0";
    let rig = rig(bdf, left_enabled);
    let station = Station {
        registration: registration_tests::mistranslated(&rig.env, &rig.arena),
        ..rig.station()
    };
    let (lines, ended) = scripted(
        |_| {},
        |console| {
            let mut park = || panic!("a run whose step failed waits for no kill");
            let run = (Form::Driver, End::Kill);
            let (found, claim) = (rig.found(), rig.claim());
            withheld::<Scripted>(station, &found, claim, run, PATIENCE, console, &mut park)
        },
    );
    let Ok(Err(why)) = ended else {
        panic!("a failed verification fails the verdict behind a proven stop: {lines:?}");
    };
    assert!(
        why.starts_with("the registration did not map and verify: "),
        "{why}"
    );
    let said = |opening: &str| {
        lines
            .iter()
            .filter(|line| line.starts_with(opening))
            .count()
    };
    assert_eq!(
        [
            "non-holder checked:",
            "non-holder driver:",
            "non-holder waiting:"
        ]
        .map(said),
        [0; 3],
        "{lines:?}"
    );
    let tail: Vec<&str> = lines[lines.len() - 4..]
        .iter()
        .map(String::as_str)
        .collect();
    assert!(
        tail[0].starts_with("non-holder stop: at-ms ") && tail[0].contains(" proven 1 "),
        "{tail:?}"
    );
    assert!(
        tail[1].starts_with("non-holder detached: at-ms "),
        "{tail:?}"
    );
    assert_eq!(tail[3], format!("non-holder verdict: failed: {why}"));
    assert!(calls().contains(&Call::Detach) && !attached().contains(bdf));
    assert!(!reached(), "no barred call reached the scripted layer");
}
