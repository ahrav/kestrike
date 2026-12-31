//! The counting seam over the scripted native layer: what it counts, what it refuses ahead of the layer below,
//! and what it keeps of a pass-through call.

use spdk_sys as sys;

use super::super::super::attach_tests::script_controller;
use super::super::super::disk_tests::{Call, SCRIPT, Scripted, calls, device_handle};
use super::super::super::native::Native;
use super::seam::{self, Counts, Registers, Seam};

/// A completion callback that does nothing.
pub(super) unsafe extern "C" fn ignored(_: *mut std::ffi::c_void, _: *const sys::spdk_nvme_cpl) {}

/// One Get Features Host Identifier for the extended identifier. The call carries what its contract asks of a
/// caller, a callback and a payload of its length that outlives every use, so a call the seam let through where
/// a case expects its refusal reaches the scripted layer as a well-formed one and fails the case's assertion.
fn get_features() -> i32 {
    let payload = Box::leak(Box::new([0u8; 16])).as_mut_ptr();
    // SAFETY: the controller handle is opaque to the scripted layer, the payload is live and writable for the
    // sixteen bytes the call names for the rest of the process, and the callback reads neither of its arguments.
    unsafe {
        Seam::<Scripted>::get_feature(
            std::ptr::without_provenance_mut(0x1000),
            0x81,
            1,
            payload.cast(),
            16,
            Some(ignored),
            std::ptr::null_mut(),
        )
    }
}

/// BARRED-AHEAD-OF-THE-LIBRARY: a call within its kind's allowance reaches the layer below and returns that
/// layer's answer; the next call of the kind answers `-EPERM` with nothing below; both are counted.
#[test]
fn a_call_within_its_allowance_passes_below_and_the_next_one_is_refused_above() {
    SCRIPT.take();
    SCRIPT.with_borrow_mut(|script| script.feature_rc = -libc::ENOMEM);
    seam::open(Counts {
        get_features: 1,
        ..Counts::default()
    });
    assert_eq!(get_features(), -libc::ENOMEM, "the layer below answered");
    assert_eq!(calls(), [Call::GetFeature]);
    assert_eq!(get_features(), -libc::EPERM, "the seam answered");
    assert_eq!(
        calls(),
        [Call::GetFeature],
        "the refused call reached nothing below"
    );
    let tally = seam::tally();
    assert_eq!(
        (tally.asked.get_features, tally.refused, tally.calls),
        (2, 1, 2)
    );
    assert_eq!(
        tally.fields(),
        "register 0 report 0 acquire 0 read 0 write 0 set-features 0 get-features 2 log-page 0 refused 1 calls 2"
    );
    assert_eq!(
        tally.judged(Counts {
            get_features: 1,
            ..Counts::default()
        }),
        Err("get-features 2 where the run makes 1, 1 calls refused at the seam".to_owned())
    );
}

/// A tally is held to the exact calls a run's road makes: a kind that was never asked fails it as a kind asked
/// too often does, and opening the tally again starts it from nothing.
#[test]
fn a_tally_is_judged_against_the_exact_calls_of_its_run() {
    SCRIPT.take();
    seam::open(Counts::default());
    assert_eq!(seam::tally().judged(Counts::default()), Ok(()));
    let road = Counts {
        register: 1,
        get_features: 1,
        ..Counts::default()
    };
    assert_eq!(
        seam::tally().judged(road),
        Err("register 0 where the run makes 1, get-features 0 where the run makes 1".to_owned())
    );
    assert_eq!(get_features(), -libc::EPERM);
    seam::open(road);
    assert_eq!(seam::tally().calls, 0, "a new run's tally starts empty");
    assert_eq!(seam::tally().refused, 0);
}

#[test]
fn the_seam_passes_the_removal_flag_and_the_one_controller_rule_of_the_layer_below() {
    const CONTROLLER: usize = 0x1000;
    let ids = (0x1d0f, 0x8061);
    for (requested, one_controller) in [(false, false), (false, true), (true, false), (true, true)]
    {
        SCRIPT.take();
        SCRIPT.with_borrow_mut(|script| {
            script.pci = Some(ids);
            script.requested = requested;
            script.one_controller = one_controller;
        });
        seam::open(Counts::default());
        // SAFETY: the scripted layer treats the controller and device pointers as opaque handles.
        let (device, answered) = unsafe {
            let controller = std::ptr::without_provenance_mut(CONTROLLER);
            let (device, read) = Seam::<Scripted>::pci_device(controller).expect("a PCI device");
            assert_eq!(read, ids);
            let answered = Seam::<Scripted>::release_requested(device.as_ptr());
            (device.addr().get(), answered)
        };
        assert_eq!(
            (answered, Seam::<Scripted>::one_controller()),
            (requested, one_controller)
        );
        assert_eq!(device, device_handle(CONTROLLER));
        let named = SCRIPT.with_borrow(|script| script.handles.clone());
        assert_eq!(
            (calls(), named),
            (vec![Call::Pci, Call::Requested], vec![CONTROLLER, device])
        );
        let tally = seam::tally();
        assert_eq!(
            (tally.calls, tally.refused, tally.asked),
            (2, 0, Counts::default())
        );
    }
    SCRIPT.take();
    // SAFETY: the scripted layer treats the controller pointer as an opaque handle.
    let absent =
        unsafe { Seam::<Scripted>::pci_device(std::ptr::without_provenance_mut(CONTROLLER)) };
    assert_eq!((absent, calls()), (None, vec![Call::Pci]));
}

/// The seam keeps the last register read with the count of reads, and the controller ID of the Identify data a
/// driver read through it, and passes each answer on unchanged.
#[test]
fn the_seam_keeps_the_last_register_read_and_the_controller_id_it_passed_on() {
    SCRIPT.take();
    script_controller("vol0123456789abcdef0", 9);
    SCRIPT.with_borrow_mut(|script| {
        script.controller.as_mut().unwrap().cntlid = 0x0bad;
        script
            .registers
            .extend([(0x0046_0001, 1), (0x0046_0000, 0)]);
    });
    seam::open(Counts::default());
    assert_eq!(
        (seam::tally().registers, seam::tally().controller),
        (None, None)
    );
    let controller = std::ptr::without_provenance_mut(0x1000);
    // SAFETY: the scripted layer treats the controller pointer as an opaque handle and answers each call from its
    // script.
    let (first, second, identity) = unsafe {
        (
            Seam::<Scripted>::registers(controller),
            Seam::<Scripted>::registers(controller),
            Seam::<Scripted>::controller_data(controller),
        )
    };
    assert_eq!((first, second), ((0x0046_0001, 1), (0x0046_0000, 0)));
    assert!(!identity.is_null());
    let tally = seam::tally();
    assert_eq!(
        tally.registers,
        Some(Registers {
            reads: 2,
            cc: 0x0046_0000,
            csts: 0
        })
    );
    assert_eq!(tally.controller, Some(0x0bad));
    assert_eq!(
        (tally.calls, tally.refused, tally.asked),
        (3, 0, Counts::default())
    );
}

fn submitted(write: bool) -> i32 {
    let ns = std::ptr::without_provenance_mut::<sys::spdk_nvme_ns>(0x2000);
    let qpair = std::ptr::without_provenance_mut::<sys::spdk_nvme_qpair>(0x3000);
    let payload = Box::leak(Box::new([0u8; 512])).as_mut_ptr().cast();
    let none = std::ptr::null_mut();
    // SAFETY: the scripted layer treats the namespace and the queue pair as opaque handles, the payload is live
    // for the rest of the process, and the callback reads neither of its arguments.
    unsafe {
        match write {
            true => Seam::<Scripted>::write(ns, qpair, payload, 0, 1, Some(ignored), none),
            false => Seam::<Scripted>::read(ns, qpair, payload, 0, 1, Some(ignored), none),
        }
    }
}

#[test]
fn a_plant_ends_its_thread_behind_the_chosen_accepted_read_or_write_and_not_behind_a_refused_one() {
    SCRIPT.take();
    seam::open_wide();
    assert_eq!(seam::plant(2), 0);
    assert_eq!(submitted(true), 0, "the first accepted command");
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    assert_eq!(
        submitted(false),
        -libc::ENOMEM,
        "a refused command counts for no plant"
    );
    let ended = std::panic::catch_unwind(|| submitted(false));
    let said = ended.unwrap_err();
    assert_eq!(
        said.downcast_ref::<String>().map(String::as_str),
        Some(seam::PLANTED)
    );
    assert_eq!(
        calls(),
        [Call::Submit, Call::Submit, Call::Submit],
        "the layer below took the command ahead of the end"
    );
    assert_eq!(submitted(true), 0, "a plant ends its thread once");
    assert_eq!(seam::plant(1), 0, "the plant that ended a thread is spent");
    seam::open_wide();
    assert_eq!(submitted(true), 0, "a tally opened anew holds no plant");
}
