//! The count of open files over the fixture kernel's block devices, through
//! `Binder::bind`.
//!
//! The fixture's kernel sets a namespace's soft block size from its count
//! of open files, as [`fake_disk`](super::super::fake_disk) states, and
//! notes at each `unbind` write of the `nvme` driver how many open files
//! stood outside the binder. A case stands an open file that no table of
//! the fixture's process table shows, so the check's walk passes it, and
//! reads what the count answers.

use std::fs;

use super::super::binder::{BindError, Binder, mappings_path};
use super::super::binder_tests::{ALLOWLISTED, bind_volume, new_binder};
use super::super::fake_disk::{Reference, hold_open, outside, soft_size};
use super::super::fixture::{BDF, FakeKernel, Fixture, VOLUME};
use super::super::identity::IdentityError;
use super::first_open_size;

/// The volume's namespace in the fixture tree.
const NAMESPACE: &str = "nvme1n1";

/// The device calls of a bind that finds the namespace unused, on a
/// fixture whose namespace has 512-byte logical blocks: the canary is the
/// logical block size.
const CALLS: [&str; 8] = [
    "geometry nvme1n1",
    "size nvme1n1",
    "set nvme1n1 512",
    "open nvme1n1",
    "size nvme1n1",
    "claim nvme1n1",
    "size nvme1n1",
    "sync nvme1n1",
];

/// The fixture host with the volume's namespace of 512-byte logical blocks
/// and an odd count of 4,096-byte blocks, so a first open sets 4,096 bytes
/// on every page size and the canary is 512 bytes.
fn fixture() -> Fixture {
    let fixture = Fixture::new(512);
    let sectors = ((64u64 << 30) + 4096) / 512;
    fixture.file("sys/class/nvme/nvme1/nvme1n1/size", &format!("{sectors}\n"));
    fixture
}

/// The fixture's writes of the controller's driver files, in order, as
/// `<file>=<value>`.
fn driver_writes(binder: &Binder<FakeKernel>) -> Vec<String> {
    let writes = binder.kernel.writes.borrow();
    writes
        .iter()
        .map(|(path, value)| format!("{}={value}", path.rsplit('/').next().unwrap()))
        .collect()
}

/// What a bind that the count refused leaves: no driver write, the
/// controller on `nvme` with no override, and no record.
fn left_as_found(fixture: &Fixture, binder: &Binder<FakeKernel>) {
    assert_eq!(driver_writes(binder), [] as [&str; 0]);
    assert_eq!(fixture.host.driver(BDF).as_deref(), Some("nvme"));
    assert_eq!(fixture.host.driver_override(BDF), Some(None));
    assert!(!mappings_path(&fixture.state_dir()).exists());
}

/// The size the kernel sets at a first open, for each geometry: the
/// logical block size doubles up to the page size while the device holds
/// an even count of blocks of it.
#[test]
fn a_first_open_sets_the_greatest_block_size_that_divides_the_device_up_to_a_page() {
    const KIB: u64 = 1024;
    let cases = [
        // An EBS volume of whole gibibytes with 512-byte blocks.
        (512, 64 << 30, 4096, 4096),
        (512, 64 << 30, 16384, 16384),
        (512, 64 << 30, 65536, 65536),
        // A size that is an odd count of some block size stops there.
        (512, 3 * 512, 4096, 512),
        (512, 3 * KIB, 4096, 1024),
        (512, 6 * KIB, 4096, 2048),
        (512, 12 * KIB, 4096, 4096),
        (512, 12 * KIB, 65536, 4096),
        // A logical block size at or above the page size stands.
        (4096, 64 << 30, 4096, 4096),
        (4096, 3 * 4096, 4096, 4096),
        (4096, 3 * 4096, 65536, 4096),
        (4096, 64 << 30, 16384, 16384),
        (16384, 64 << 30, 4096, 16384),
        // An empty device takes the page size.
        (512, 0, 4096, 4096),
    ];
    for (logical, bytes, page, first) in cases {
        assert_eq!(
            first_open_size(logical, bytes, page),
            first,
            "{logical}-byte blocks, {bytes} bytes, {page}-byte pages"
        );
    }
}

/// A bind of a namespace nothing holds makes the count's calls in their
/// order ahead of every driver write, finds no open file, and leaves the
/// size a first open sets.
#[test]
fn a_bind_of_an_unused_namespace_counts_no_open_file_and_moves() {
    let fixture = fixture();
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(*binder.kernel.disk.calls.borrow(), CALLS);
    assert_eq!(
        driver_writes(&binder),
        [
            "driver_override=vfio-pci",
            "unbind=0000:00:1f.0",
            "bind=0000:00:1f.0"
        ]
    );
    assert_eq!(*binder.kernel.disk.outside_at_unbind.borrow(), [0]);
    assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096);
}

/// The open files the walk cannot see, each on the device the case names.
const UNSEEN: [(&str, Reference); 5] = [
    (NAMESPACE, Reference::ForkChild),
    (NAMESPACE, Reference::InFlight),
    (NAMESPACE, Reference::Registered),
    (NAMESPACE, Reference::Mapping),
    ("nvme1n1p1", Reference::ForkChild),
];

/// An open file of the namespace or of a partition that no table shows
/// refuses the bind at the count, whatever holds its one reference: no
/// driver write, no record, and the size as found.
#[test]
fn an_open_file_no_table_shows_refuses_the_bind_before_any_driver_write() {
    for (device, reference) in UNSEEN {
        let fixture = fixture();
        if device != NAMESPACE {
            fixture.partition(NAMESPACE, device);
        }
        hold_open(&fixture.host, NAMESPACE, device, reference);
        let binder = new_binder(&fixture);
        let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
        assert!(
            matches!(&refusal, BindError::Identity(IdentityError::OpenFile(name)) if name == NAMESPACE),
            "{device} {reference:?}: {refusal:?}"
        );
        left_as_found(&fixture, &binder);
        assert_eq!(
            soft_size(&fixture.host, NAMESPACE),
            4096,
            "{device} {reference:?}"
        );
        assert_eq!(outside(&fixture.host, NAMESPACE), 1);
    }
}

/// The refusal says what the kernel counted and that the check's readings
/// did not show it, behind the name the other refusals print. It claims
/// nothing of the process tables: a descriptor opened behind the check's
/// last read of its table is counted too.
#[test]
fn the_count_s_refusal_prints_what_stands_and_that_the_check_did_not_show_it() {
    let fixture = fixture();
    hold_open(&fixture.host, NAMESPACE, NAMESPACE, Reference::Mapping);
    let refusal = bind_volume(&new_binder(&fixture), VOLUME, ALLOWLISTED).unwrap_err();
    assert_eq!(
        refusal.to_string(),
        "Identity(OpenFile(\"nvme1n1\")): the kernel counts an open file of nvme1n1 or of one \
         of its partitions that the check's readings did not show"
    );
}

/// Once the open file is released, the next bind's first open finds none
/// and the bind moves.
#[test]
fn a_bind_moves_once_the_open_file_is_released() {
    let fixture = fixture();
    let held = hold_open(&fixture.host, NAMESPACE, NAMESPACE, Reference::InFlight);
    let binder = new_binder(&fixture);
    assert!(bind_volume(&binder, VOLUME, ALLOWLISTED).is_err());
    fs::remove_file(held).unwrap();
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(*binder.kernel.disk.outside_at_unbind.borrow(), [0]);
    assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096);
}

/// The canary differs from the first open's size whatever the geometry: a
/// namespace whose first open sets its logical block size takes twice
/// that size, and an open file refuses its bind as it does any other.
#[test]
fn a_namespace_whose_first_open_sets_its_logical_block_size_takes_a_canary_twice_it() {
    let fixture = Fixture::new(4096);
    let sectors = ((64u64 << 30) + 4096) / 512;
    fixture.file("sys/class/nvme/nvme1/nvme1n1/size", &format!("{sectors}\n"));
    hold_open(&fixture.host, NAMESPACE, NAMESPACE, Reference::ForkChild);
    let binder = new_binder(&fixture);
    let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
    assert!(
        matches!(&refusal, BindError::Identity(IdentityError::OpenFile(name)) if name == NAMESPACE),
        "{refusal:?}"
    );
    assert_eq!(binder.kernel.disk.calls.borrow()[2], "set nvme1n1 8192");
    left_as_found(&fixture, &binder);
    assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096);
}

/// On a kernel that set the first open's size at every open, the second
/// claim would read that size beside any open file. The control open
/// reads it first, so the count has no answer there and the bind never
/// moves.
#[test]
fn a_kernel_that_sets_the_size_at_every_open_gets_no_answer() {
    let fixture = fixture();
    hold_open(&fixture.host, NAMESPACE, NAMESPACE, Reference::Registered);
    let binder = new_binder(&fixture);
    binder.kernel.disk.every_open_resets.set(true);
    let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
    assert!(
        matches!(
            refusal,
            BindError::Identity(IdentityError::Unverifiable("control"))
        ),
        "{refusal:?}"
    );
    assert_eq!(binder.kernel.disk.calls.borrow()[..5], CALLS[..5]);
    left_as_found(&fixture, &binder);
    assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096);
}

/// A second claim that reads neither the canary nor the first open's size
/// tells nothing of the count: no answer, and the size as found.
#[test]
fn a_second_claim_that_reads_a_third_size_gets_no_answer() {
    let fixture = fixture();
    let binder = new_binder(&fixture);
    let size = fixture.root.join("blockdev").join(NAMESPACE).join("size");
    binder.kernel.disk.before_call.replace(Some((
        6,
        Box::new(move || fs::write(size, "2048\n").unwrap()),
    )));
    let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
    assert!(
        matches!(
            refusal,
            BindError::Identity(IdentityError::Unverifiable("blocksize"))
        ),
        "{refusal:?}"
    );
    left_as_found(&fixture, &binder);
    assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096);
}

/// A logical block size that is no power of two gives no first open's
/// size: no answer, with nothing set.
#[test]
fn a_logical_block_size_that_is_no_power_of_two_gets_no_answer() {
    for logical in [768, 0] {
        let fixture = fixture();
        let binder = new_binder(&fixture);
        binder.kernel.disk.logical.set(Some(logical));
        let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
        assert!(
            matches!(
                refusal,
                BindError::Identity(IdentityError::Unverifiable("blocksize"))
            ),
            "{logical}: {refusal:?}"
        );
        assert_eq!(*binder.kernel.disk.calls.borrow(), CALLS[..2]);
        left_as_found(&fixture, &binder);
    }
}

/// Without `CAP_SYS_ADMIN` the kernel refuses the canary: no answer, with
/// nothing set.
#[test]
fn a_binder_the_kernel_refuses_the_canary_gets_no_answer() {
    let fixture = fixture();
    let binder = new_binder(&fixture);
    binder.kernel.disk.privileged.set(false);
    let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
    assert!(
        matches!(
            refusal,
            BindError::Identity(IdentityError::Unverifiable("canary"))
        ),
        "{refusal:?}"
    );
    assert_eq!(*binder.kernel.disk.calls.borrow(), CALLS[..3]);
    left_as_found(&fixture, &binder);
    assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096);
}

/// Puts another file at the namespace's node path, with the device's node
/// kept aside, before the device call at `place`.
fn substitute_before(fixture: &Fixture, binder: &Binder<FakeKernel>, place: usize) {
    let node = fixture.host.dev.join(NAMESPACE);
    let aside = fixture.host.dev.join("aside");
    binder.kernel.disk.before_call.replace(Some((
        place,
        Box::new(move || {
            fs::rename(&node, aside).unwrap();
            fs::write(node, "").unwrap();
        }),
    )));
}

/// A file put at the node's path behind the check's claim is not the
/// device the check claimed. At the control open the binder still holds
/// the claim and sets the size as found again. At the second claim it
/// holds no descriptor of the device, so the canary stays until the next
/// open that finds no open file, which is the next bind's.
#[test]
fn another_file_at_the_node_s_path_refuses_as_substituted() {
    for (place, size_left) in [(3, 4096), (5, 512)] {
        let fixture = fixture();
        let binder = new_binder(&fixture);
        substitute_before(&fixture, &binder, place);
        let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
        assert!(
            matches!(&refusal, BindError::Identity(IdentityError::Substituted(name)) if name == NAMESPACE),
            "{place}: {refusal:?}"
        );
        left_as_found(&fixture, &binder);
        assert_eq!(soft_size(&fixture.host, NAMESPACE), size_left, "{place}");
        let node = fixture.host.dev.join(NAMESPACE);
        fs::rename(fixture.host.dev.join("aside"), node).unwrap();
        let next = new_binder(&fixture);
        bind_volume(&next, VOLUME, ALLOWLISTED).unwrap();
        assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096, "{place}");
    }
}

/// What a bind answers when the device calls at `fails` fail, beside an
/// open file outside the binder when `held`, and the size it leaves.
struct Failed {
    fails: &'static [usize],
    held: bool,
    refusal: IdentityError,
    size_left: u32,
}

/// A failure at each call of the count, and at each set of the size as
/// found behind a refusal: the bind refuses before any driver write and
/// leaves no record. The size is as found wherever the binder still held
/// a descriptor of the device and the kernel took the set; where it did
/// not, the canary stays, and the next bind's first open, once no open
/// file stands, sets the first open's size again.
#[test]
fn a_failure_at_each_call_of_the_count_refuses_before_any_driver_write() {
    let row = |fails, held, refusal, size_left| Failed {
        fails,
        held,
        refusal,
        size_left,
    };
    let unverifiable = IdentityError::Unverifiable;
    let cases = [
        row(&[0], false, unverifiable("blocksize"), 4096),
        row(&[1], false, unverifiable("blocksize"), 4096),
        row(&[2], false, unverifiable("canary"), 4096),
        row(&[3], false, unverifiable("control"), 4096),
        row(&[4], false, unverifiable("control"), 4096),
        row(&[5], false, IdentityError::InUse(NAMESPACE.into()), 512),
        row(&[6], false, unverifiable("blocksize"), 4096),
        row(&[7], false, unverifiable("sync"), 4096),
        // The set of the size as found fails behind each refusal that
        // makes one.
        row(&[3, 4], false, unverifiable("control"), 512),
        row(&[4, 5], false, unverifiable("control"), 512),
        row(&[6, 7], true, unverifiable("blocksize"), 512),
        row(&[7], true, IdentityError::OpenFile(NAMESPACE.into()), 512),
    ];
    // Every call of a bind that moves has its row.
    for (place, call) in CALLS.iter().enumerate() {
        assert!(
            cases.iter().any(|case| case.fails == [place] && !case.held),
            "{call}"
        );
    }
    for case in cases {
        let fixture = fixture();
        let held = case
            .held
            .then(|| hold_open(&fixture.host, NAMESPACE, NAMESPACE, Reference::Mapping));
        let binder = new_binder(&fixture);
        let fails = case.fails.iter().map(|place| (*place, libc::EIO));
        binder.kernel.disk.fail.borrow_mut().extend(fails);
        let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
        let BindError::Identity(refusal) = refusal else {
            panic!("{:?}: {refusal:?}", case.fails);
        };
        assert_eq!(refusal, case.refusal, "{:?}", case.fails);
        left_as_found(&fixture, &binder);
        assert_eq!(
            soft_size(&fixture.host, NAMESPACE),
            case.size_left,
            "{:?}",
            case.fails
        );
        if let Some(held) = held {
            fs::remove_file(held).unwrap();
        }
        let next = new_binder(&fixture);
        bind_volume(&next, VOLUME, ALLOWLISTED).unwrap();
        assert_eq!(*next.kernel.disk.outside_at_unbind.borrow(), [0]);
        assert_eq!(
            soft_size(&fixture.host, NAMESPACE),
            4096,
            "{:?}",
            case.fails
        );
    }
}

/// The count judges the open files that exist at the second claim's open.
/// A process that opens the namespace afresh between the binder's close
/// and that open finds no open file, so the kernel sets the first open's
/// size for it and the second claim reads that size: the bind moves
/// beside it. A gate on new opens closes this window; the count alone
/// does not.
#[test]
fn a_file_opened_afresh_between_the_binder_s_two_claims_is_not_counted() {
    let fixture = fixture();
    let binder = new_binder(&fixture);
    let host = fixture.host.clone();
    binder.kernel.disk.before_call.replace(Some((
        5,
        Box::new(move || {
            // The opener is the device's first: the kernel sets the size.
            fs::remove_file(host.root.join("blockdev").join(NAMESPACE).join("size")).unwrap();
            hold_open(&host, NAMESPACE, NAMESPACE, Reference::Mapping);
        }),
    )));
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    assert_eq!(*binder.kernel.disk.calls.borrow(), CALLS);
    assert_eq!(*binder.kernel.disk.outside_at_unbind.borrow(), [1]);
}

#[test]
fn a_geometry_the_count_reads_that_differs_from_the_resolved_one_refuses_as_changed() {
    const BYTES: u64 = (64 << 30) + 4096;
    type Change = fn(&Fixture, &Binder<FakeKernel>);
    let rows: [(&str, Change, bool); 3] = [
        ("no change", |_, _| (), false),
        (
            "a size that grew behind the last resolution",
            |fixture, binder| {
                let size = fixture.root.join("sys/class/nvme/nvme1/nvme1n1/size");
                let sectors = ((128u64 << 30) + 4096) / 512;
                binder.kernel.disk.before_call.replace(Some((
                    0,
                    Box::new(move || fs::write(size, format!("{sectors}\n")).unwrap()),
                )));
            },
            true,
        ),
        (
            "a device that answers another logical block size than sysfs states",
            |_, binder| binder.kernel.disk.logical.set(Some(4096)),
            true,
        ),
    ];
    for (name, change, changed) in rows {
        let fixture = fixture();
        let binder = new_binder(&fixture);
        change(&fixture, &binder);
        let bound = bind_volume(&binder, VOLUME, ALLOWLISTED);
        let calls = binder.kernel.disk.calls.borrow();
        let counted: Vec<&str> = (calls.iter())
            .map(|call| call.split(' ').next().unwrap())
            .collect();
        assert_eq!(
            counted,
            [
                "geometry", "size", "set", "open", "size", "claim", "size", "sync"
            ],
            "{name}: the count ran whole"
        );
        if changed {
            assert!(
                matches!(bound, Err(BindError::Changed)),
                "{name}: {bound:?}"
            );
            left_as_found(&fixture, &binder);
        } else {
            let nvme = bound.unwrap().nvme.unwrap();
            assert_eq!((nvme.sector_size, nvme.capacity), (512, BYTES), "{name}");
            assert_eq!(fixture.host.driver(BDF).as_deref(), Some("vfio-pci"));
        }
    }
}
