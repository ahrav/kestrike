use super::authority::AttachAuthority;
use super::fixture::{Fixture, StandInType, remove_unmounted};
use super::mappings_tests;
use super::record_step::{RecordStep, SCRIPT, Script, Scripted, scripted_run};
use super::{Mappings, Metadata, OwnerLock};
use crate::failover::admission::{
    AdmissionError, FreshError, IoCause, LocalEntry, LocalStep, Unwritten,
};
use crate::failover::assignment::{Assignment, AuthenticatedAssignment};
use crate::failover::assignment_tests::{HOST_KEY, other_record, record, sample, verified};
use crate::failover::record::{LocalRecord, RecordError};
use crate::failover::restart::Local;
use crate::failover::single_reach::{HoldRecords, HoldSource};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(crate) struct Setup {
    pub(crate) lock: OwnerLock,
    host: Fixture,
    root: PathBuf,
    parent: PathBuf,
    pub(crate) state: PathBuf,
}
impl Setup {
    pub(crate) fn new() -> Self {
        Self::seeded(&record())
    }
    /// A setup whose local record is a differently bound record the fresh path draws over: the record of attachment `attach-0` of the sample instance and volume. An earlier attachment of one volume is a retirement trigger the fresh-acquisition preconditions check; here it serves only as a valid record of another binding.
    fn earlier() -> Self {
        Self::seeded(&earlier_record())
    }
    fn seeded(seed: &LocalRecord) -> Self {
        /// The setup's own directory until the setup is formed: a step that panics ahead of that removes it, and
        /// the formed setup's drop removes it from then on.
        struct Unformed(Option<PathBuf>);
        impl Drop for Unformed {
            fn drop(&mut self) {
                if let Some(parent) = self.0.take() {
                    let _removed = fs::remove_dir_all(parent);
                }
            }
        }
        let host = Fixture::new(512);
        let root = fs::canonicalize(&host.root).unwrap();
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let own = crate::scratch::own_dir(&states(owner), "s", 0o700);
        let state = own.join("s");
        let mut unformed = Unformed(Some(own));
        super::prepare_state_dir(&state, owner).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let mut lock = OwnerLock::acquire(&state).unwrap();
        mappings_tests::sample(None)
            .write(&state.join("mappings"))
            .unwrap();
        lock.persist_local(seed).unwrap();
        private(&state.join("host.key"), &HOST_KEY);
        private(
            &state.join("assignment"),
            &sample().sign(&HOST_KEY).unwrap(),
        );
        let parent = unformed.0.take().unwrap();
        Self {
            host,
            root,
            parent,
            state,
            lock,
        }
    }
    pub(crate) fn host(&self) -> &super::Host {
        &self.host.host
    }
    fn prepare(&mut self) -> Result<AttachAuthority, AdmissionError> {
        self.lock
            .prepare_verified(&self.host.host, &Placement, assignment())
    }
    /// Assigning the lock of `root` to `self.lock` drops the setup's lock before `OwnerLock::acquire(&self.state)`
    /// runs.
    pub(crate) fn relock(&mut self) {
        self.lock = super::fixture::acquired_once_free(&self.root).unwrap();
        self.lock = super::fixture::acquired_once_free(&self.state).unwrap();
    }
}
impl Drop for Setup {
    /// A panicking test keeps its own panic: the removal's error is checked only outside an unwind.
    fn drop(&mut self) {
        let state = remove_unmounted(&self.state);
        let parent = remove_unmounted(&self.parent);
        if !std::thread::panicking() {
            state.and(parent).unwrap();
        }
    }
}
/// `states` prepares the parent of the test cases' scratch directories for `owner`.
pub(crate) fn states(owner: u32) -> PathBuf {
    let states = std::env::var_os("HOME")
        .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from)
        .join(".tmp/kestrike-authority-tests");
    super::prepare_state_dir(&states, owner).unwrap();
    states
}
pub(crate) fn private(path: &Path, bytes: &[u8]) {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    f.write_all(bytes).unwrap();
}
fn assignment() -> AuthenticatedAssignment {
    verified(&sample())
}
/// Instance metadata that a refusal ahead of the metadata checks never reaches.
struct Unreached;
impl Metadata for Unreached {
    fn get(&self, path: &str) -> io::Result<String> {
        panic!("a refused admission reached the instance metadata at {path}")
    }
}
/// Instance metadata naming the sample assignment's instance and availability zone.
pub(crate) struct Placement;
impl Metadata for Placement {
    fn get(&self, path: &str) -> io::Result<String> {
        Ok(match path {
            "instance-id" => sample().instance,
            "placement/availability-zone" => sample().az,
            _ => panic!("unexpected metadata path"),
        })
    }
}
#[test]
fn a_teardown_whose_state_path_holds_no_entry_panics_and_removes_the_setup_s_own_directory() {
    let setup = Setup::new();
    let own = setup.parent.clone();
    let moved = setup.state.with_extension("moved");
    fs::rename(&setup.state, &moved).unwrap();
    let torn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(setup)));
    let left = fs::symlink_metadata(&own).map(drop);
    assert_eq!(
        (torn.is_err(), left.map_err(|error| error.kind())),
        (true, Err(io::ErrorKind::NotFound)),
        "(the teardown panics, the setup's own directory {})",
        own.display()
    );
}
#[test]
fn fresh_records_activate_without_assignment_admission() {
    use crate::failover::fresh::Refusals;
    use crate::failover::fresh::tests::{self, Card, Log};
    use crate::failover::restart::LocalSource;
    use crate::storage::store_tests::{client, shard};
    for stale in [false, true] {
        let setup = owner_setup();
        fs::remove_file(setup.state.join("host.key")).unwrap();
        fs::remove_file(setup.state.join("assignment")).unwrap();
        if stale {
            private(&setup.state.join("assignment"), &[0; 658]);
        }
        let store = tests::store(tests::shard_record(0), tests::volume_record());
        let log = Log::default();
        let mut card = Card::new(&log);
        let mut local = owner_records(&setup);
        let activated = tests::fresh_of(shard(), tests::holder())
            .run(
                &mut client(&store),
                &mut tests::plane(),
                &mut local,
                &mut card,
                &mut Refusals::default(),
            )
            .unwrap();
        assert!(activated.fencing().coverage().is_some());
        assert_eq!(local.local().unwrap(), tests::local_record());
        assert_eq!(
            log.borrow().as_slice(),
            [
                "host", "register", "acquire", "report", "look", "write", "read"
            ]
        );
    }
}

#[test]
fn fresh_records_retain_refusal_across_adapter_recreation() {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    use crate::failover::restart::LocalSource;
    let mut setup = Setup::new();
    let prepared = {
        let mut local = fresh_records(&setup);
        let prepared = local.persist(&holder(), 0, record().pair().key).unwrap();
        local.retain_refusal(&prepared).unwrap();
        prepared
    };
    assert_eq!(
        LocalRecord::decode(&fs::read(marker_path(&setup, &record())).unwrap()),
        Ok(prepared)
    );
    assert_eq!(setup.lock.local(), Err(Local::Retained));
    assert_eq!(setup.prepare().unwrap_err(), AdmissionError::Retained);
    assert_eq!(
        setup.lock.prepare_fresh_verified(
            &setup.host.host,
            &Placement,
            &assignment(),
            0,
            crate::failover::identity::Key::attachment(assignment().fields().incarnation),
            || -> Result<(), ()> { panic!("a retained refusal runs no compare-and-swap") },
        ),
        Err(FreshError::Admission(AdmissionError::Retained))
    );
    let mut local = fresh_records(&setup);
    assert_eq!(local.local(), Err(Local::Retained));
    assert_eq!(
        local.persist(&holder(), 0, record().pair().key),
        Err(AdmissionError::Retained)
    );
    let unmarked = Setup::new();
    let mut local = fresh_records(&unmarked);
    assert_eq!(local.local(), Ok(record()));
    local.key = crate::failover::identity::Key::attachment(
        crate::failover::identity::Incarnation::new(900).unwrap(),
    );
    assert_eq!(local.local(), Err(Local::Binding));
    local.key = record().pair().key;
    local.binding.attachment = "attach-replacement".into();
    assert_eq!(local.local(), Err(Local::Binding));
}

/// Each mismatch of the holder, the binding, the instance metadata or the mappings file refuses `persist` with its
/// own error, and the authority file remains unchanged.
#[test]
fn fresh_records_persist_refuses_each_mismatch_before_writing() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    use crate::failover::poll::Holder;
    use crate::failover::record::Binding;
    struct Instance(String);
    impl Metadata for Instance {
        fn get(&self, path: &str) -> io::Result<String> {
            assert_eq!(path, "instance-id");
            Ok(self.0.clone())
        }
    }
    let own = record().binding().instance.clone();
    let unchanged = |_: &mut Mappings| {};
    let eni_only = |m: &mut Mappings| {
        m.nvme = None;
        m.eni = Some(mappings_tests::eni(1));
    };
    let other_instance = |m: &mut Mappings| m.instance = "i-0fffffffffffffff0".into();
    let other_boot = |m: &mut Mappings| m.boot = "new-boot".into();
    let other_nvme =
        |m: &mut Mappings| m.nvme.as_mut().unwrap().volume = "vol-0fffffffffffffff0".into();
    let mut other_volume = holder();
    other_volume.volume = crate::failover::records::VolumeId::new("vol-ff").unwrap();
    let mut other_host_instance = holder();
    other_host_instance.instance = InstanceId::new("i-0fffffffffffffff0").unwrap();
    let mut other_binding = record().binding().clone();
    other_binding.instance = "i-0fffffffffffffff0".into();
    let same = record().binding().clone();
    type Case<'a> = (
        &'a str,
        &'a str,
        &'a dyn Fn(&mut Mappings),
        Holder,
        Binding,
        AdmissionError,
    );
    let cases: Vec<Case<'_>> = vec![
        (
            "instance metadata",
            "i-0fffffffffffffff0",
            &unchanged,
            holder(),
            same.clone(),
            AdmissionError::Instance,
        ),
        (
            "holder volume",
            &own,
            &unchanged,
            other_volume,
            same.clone(),
            AdmissionError::Binding,
        ),
        (
            "holder instance",
            &own,
            &unchanged,
            other_host_instance,
            same.clone(),
            AdmissionError::Binding,
        ),
        (
            "binding instance",
            &own,
            &unchanged,
            holder(),
            other_binding,
            AdmissionError::Binding,
        ),
        (
            "eni only",
            &own,
            &eni_only,
            holder(),
            same.clone(),
            AdmissionError::Volume,
        ),
        (
            "mappings instance",
            &own,
            &other_instance,
            holder(),
            same.clone(),
            AdmissionError::Binding,
        ),
        (
            "mappings boot",
            &own,
            &other_boot,
            holder(),
            same.clone(),
            AdmissionError::Binding,
        ),
        (
            "nvme volume",
            &own,
            &other_nvme,
            holder(),
            same,
            AdmissionError::Volume,
        ),
    ];
    for (name, instance, mappings, holder, binding, expected) in cases {
        let mut setup = Setup::new();
        let mut written = mappings_tests::sample(None);
        mappings(&mut written);
        if written != mappings_tests::sample(None) {
            written.write(&setup.state.join("mappings")).unwrap();
        }
        let before = snapshot(&setup);
        let metadata = Instance(instance.to_owned());
        let mut local = super::authority::FreshRecords {
            lock: &mut setup.lock,
            host: &setup.host.host,
            metadata: &metadata,
            binding,
            key: record().pair().key,
        };
        assert_eq!(
            local.persist(&holder, 0, record().pair().key),
            Err(expected),
            "{name}"
        );
        assert_eq!(snapshot(&setup), before, "{name}");
    }
}

pub(crate) fn marker_files(setup: &Setup) -> usize {
    fs::read_dir(&setup.state)
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy()
                .starts_with(super::authority::REFUSAL_PREFIX)
        })
        .count()
}

/// The entries of the state directory under the hold's prefix, its staging file included.
pub(crate) fn hold_files(setup: &Setup) -> usize {
    holds_in(&setup.state)
}

fn holds_in(state: &Path) -> usize {
    fs::read_dir(state)
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy()
                .starts_with(super::authority::UNCONFIRMED_PREFIX)
        })
        .count()
}

/// `OwnerLock` derives admission reach from the device kind and PCI identity in the locked mappings file. An instance
/// storage row passes the deletion check for `None` and `Some(true)`. Attached and shared rows, including crossed
/// instance storage pairs, require `delete_on_termination == Some(false)`. For `None` or `Some(true)`,
/// `prepare_fresh_verified` returns `FreshError::Admission(AdmissionError::DeleteOnTermination)` before any record
/// step and the compare-and-swap.
#[test]
fn the_owner_lock_admits_an_instance_storage_device_under_every_deletion_observation() {
    use super::DeviceKind::{Ebs, Hdd, Nvme};
    let rows = [
        (Nvme, (0x1d0f, 0xcd01), None, true),
        (Nvme, (0x1d0f, 0xcd01), Some(true), true),
        (Nvme, (0x1d0f, 0xcd01), Some(false), true),
        (Hdd, (0x1d0f, 0xcd02), None, true),
        (Hdd, (0x1d0f, 0xcd02), Some(true), true),
        (Hdd, (0x1d0f, 0xcd02), Some(false), true),
        (Ebs, (0x1d0f, 0x8061), None, false),
        (Ebs, (0x1d0f, 0x8061), Some(true), false),
        (Ebs, (0x1d0f, 0x8061), Some(false), true),
        (Hdd, (0x1d0f, 0x8061), None, false),
        (Hdd, (0x1d0f, 0x8061), Some(true), false),
        (Hdd, (0x1d0f, 0x8061), Some(false), true),
        (Nvme, (0x1d0f, 0xcd02), None, false),
        (Nvme, (0x1d0f, 0xcd02), Some(true), false),
        (Hdd, (0x1d0f, 0xcd01), None, false),
        (Hdd, (0x1d0f, 0xcd01), Some(true), false),
    ];
    for (kind, pci, deletion, admitted) in rows {
        let _assumed = crate::storage::device::assume_supplies(kind);
        let mut setup = Setup::new();
        let mut written = mappings_tests::sample(None);
        let nvme = written.nvme.as_mut().unwrap();
        (nvme.kind, nvme.pci) = (kind, pci);
        written.write(&setup.state.join("mappings")).unwrap();
        let assignment = verified(&Assignment {
            delete_on_termination: deletion,
            ..sample()
        });
        let prepared = setup
            .lock
            .prepare_verified(setup.host(), &Placement, assignment.clone())
            .map(|authority| authority.mapped().clone());
        let expected = match admitted {
            true => Ok(written.nvme.clone().unwrap()),
            false => Err(AdmissionError::DeleteOnTermination),
        };
        assert_eq!(prepared, expected, "{kind:?} {pci:x?} {deletion:?}");
        let key = crate::failover::identity::Key::attachment(assignment.fields().incarnation);
        let before = fs::read(setup.state.join("authority")).unwrap();
        let (fresh, order, steps) = setup.fresh_under(&assignment, 0);
        if admitted {
            assert_eq!(
                fresh,
                Ok(()),
                "{kind:?} {pci:x?} {deletion:?}: the fresh preparation admits the row"
            );
            assert_eq!(
                order,
                ["record", "cas"],
                "{kind:?} {pci:x?} {deletion:?}: the local write precedes the compare-and-swap"
            );
            assert_eq!(steps, WRITE, "{kind:?} {pci:x?} {deletion:?}");
            let durable = local(&setup).unwrap();
            assert_eq!(durable.binding(), record().binding());
            assert_eq!(durable.pair().key, key);
            continue;
        }
        assert_eq!(
            fresh,
            Err(FreshError::Admission(AdmissionError::DeleteOnTermination)),
            "{kind:?} {pci:x?} {deletion:?}"
        );
        assert!(
            order.is_empty() && steps.is_empty(),
            "{kind:?} {pci:x?} {deletion:?}: {order:?} {steps:?}"
        );
        assert_eq!(fs::read(setup.state.join("authority")).unwrap(), before);
    }
}

#[test]
fn a_restart_authority_pairs_a_record_with_the_entry_of_its_own_volume_alone() {
    let setup = Setup::new();
    let agreeing = setup
        .lock
        .restart_authority(setup.host(), record())
        .unwrap()
        .unwrap();
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    assert_eq!(agreeing.mapped(), &entry);
    assert_eq!(agreeing.pair(), record().pair());
    let mut elsewhere = record().binding().clone();
    elsewhere.instance = "i-0fedcba9876543210".into();
    let foreign =
        || LocalRecord::fresh(elsewhere.clone(), record().pair().key, || Some([4; 16])).unwrap();
    let refused = setup.lock.restart_authority(setup.host(), foreign());
    assert_eq!(
        refused.unwrap().map(drop),
        Err(AdmissionError::Binding),
        "a record of another instance"
    );
    type Rewrite = (&'static str, fn(&mut Mappings), &'static str);
    let rewrites: [Rewrite; 4] = [
        (
            "another volume",
            |mappings| {
                mappings.nvme.as_mut().unwrap().volume = "vol-0fedcba9876543210".into();
            },
            "Ok(Err(Binding))",
        ),
        (
            "another instance",
            |mappings| {
                mappings.instance = "i-0fedcba9876543210".into();
            },
            "Err(Instance)",
        ),
        (
            "another boot",
            |mappings| {
                mappings.boot = "6f2a9a1c-0000-4000-8000-000000000002".into();
            },
            "Err(Boot)",
        ),
        (
            "another boot and another volume",
            |mappings| {
                mappings.boot = "6f2a9a1c-0000-4000-8000-000000000002".into();
                mappings.nvme.as_mut().unwrap().volume = "vol-0fedcba9876543210".into();
            },
            "Err(Boot)",
        ),
    ];
    for (name, rewrite, expected) in rewrites {
        let setup = Setup::new();
        let mut written = setup.lock.mappings().unwrap();
        let before = written.clone();
        rewrite(&mut written);
        assert_ne!(written, before, "{name}");
        written.write(&setup.state.join("mappings")).unwrap();
        for (held, local) in [
            ("its own record", record()),
            ("a foreign record", foreign()),
        ] {
            let refused = setup.lock.restart_authority(setup.host(), local);
            assert_eq!(
                format!("{:?}", refused.map(|admitted| admitted.map(drop))),
                expected,
                "{name}, under {held}: a file of another instance or boot is the outer error, ahead of \
                 the refusals of a record of another instance and of a file with no entry of the volume"
            );
        }
    }
    let setup = Setup::new();
    let mut bare = setup.lock.mappings().unwrap();
    bare.nvme = None;
    bare.eni = Some(mappings_tests::eni(1));
    bare.write(&setup.state.join("mappings")).unwrap();
    assert_eq!(setup.lock.mappings().unwrap().nvme, None);
    let refused = setup.lock.restart_authority(setup.host(), record());
    assert_eq!(
        refused.unwrap().map(drop),
        Err(AdmissionError::Binding),
        "a mappings file with no device entry"
    );
    let setup = Setup::new();
    fs::remove_file(setup.state.join("mappings")).unwrap();
    assert!(
        setup
            .lock
            .restart_authority(setup.host(), record())
            .is_err(),
        "an absent mappings file is the outer error"
    );
    type Missing = (&'static str, fn(&super::Host) -> PathBuf);
    let missing: [Missing; 2] = [
        ("instance", |host| {
            host.sys.join("devices/virtual/dmi/id/board_asset_tag")
        }),
        ("boot", |host| host.proc.join("sys/kernel/random/boot_id")),
    ];
    for (name, identifier) in missing {
        for mapped in [true, false] {
            let setup = Setup::new();
            fs::remove_file(identifier(setup.host())).unwrap();
            assert_eq!(setup.host().instance_and_boot(), None, "{name}");
            if !mapped {
                fs::remove_file(setup.state.join("mappings")).unwrap();
            }
            let refused = setup.lock.restart_authority(setup.host(), record());
            assert_eq!(
                refused.unwrap().map(drop),
                Err(AdmissionError::Instance),
                "a host with no {name} refuses Instance ahead of the mappings read; mappings file present: {mapped}"
            );
        }
    }
}

/// A setup host's mount table with one identifier's file covered: the fixture's two lines, the root and `sysfs` at
/// `/sys`, and a third, a `tmpfs` at the file. The first table covers the board asset tag's file and the second the
/// boot ID's.
pub(crate) fn covering_tables() -> [String; 2] {
    [
        "/sys/devices/virtual/dmi/id/board_asset_tag",
        "/proc/sys/kernel/random/boot_id",
    ]
    .map(|file| {
        format!("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ntmpfs {file} tmpfs rw 0 0\n")
    })
}

/// The premise of a case on a host that shows `table`: the covered file still reads the value the mappings file
/// records, so `instance_and_boot` gives the recorded pair, and the binder's read, which judges the cover, gives
/// none over a mount table it reads and accepts.
fn assert_covered(setup: &Setup, table: &str) {
    let recorded = setup.lock.mappings().unwrap();
    assert_eq!(
        setup.host().instance_and_boot(),
        Some((recorded.instance, recorded.boot)),
        "premise: the covered file reads the recorded value under {table:?}"
    );
    let shown = setup.host().mount_table().unwrap();
    assert!(
        super::identity::Mounts::of(&shown, setup.host()).is_ok(),
        "premise: the binder accepts the mount table {table:?}"
    );
    assert_eq!(
        setup.host().shown_instance_and_boot(),
        None,
        "premise: the binder's read gives no pair under {table:?}"
    );
}

impl Setup {
    /// Shows the setup's host `table` as its mount table, through the binder's fixture, and asserts the premise of
    /// a case under that table, as [`assert_covered`] states it.
    pub(crate) fn cover(&self, table: &str) {
        self.host.mounts(table);
        assert_covered(self, table);
    }
}

/// Takes the mount table from the calling thread of `host`, a setup's host: `proc/thread-self`, the fixture's link
/// to `proc/self`, becomes a directory of its own with no `mountinfo`, and `proc/self/mountinfo` stays readable,
/// so a read of the process's table in the thread's place still finds one.
pub(crate) fn take_mount_table(host: &super::Host) {
    let thread = host.proc.join("thread-self");
    fs::remove_file(&thread).unwrap();
    fs::create_dir(&thread).unwrap();
    let table = fs::symlink_metadata(thread.join("mountinfo")).map(drop);
    assert_eq!(
        table.map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound),
        "premise: the thread's own directory holds no mount table"
    );
    assert!(
        fs::read_to_string(host.proc.join("self/mountinfo")).is_ok_and(|table| !table.is_empty()),
        "premise: the process's mount table stays readable"
    );
}

/// Takes the mount table from a setup's host, as [`take_mount_table`] does, and asserts the premise of a case on
/// such a host: both identifier files read the values the mappings file records, so `instance_and_boot` gives the
/// recorded pair, and the binder's read, which finds no table to read, gives none.
pub(crate) fn remove_mount_table(setup: &Setup) {
    take_mount_table(setup.host());
    let recorded = setup.lock.mappings().unwrap();
    assert_eq!(
        setup.host().instance_and_boot(),
        Some((recorded.instance, recorded.boot)),
        "premise: both identifier files read the recorded values"
    );
    assert!(
        setup.host().mount_table().is_err(),
        "premise: the host's mount table cannot be read"
    );
    assert_eq!(
        setup.host().shown_instance_and_boot(),
        None,
        "premise: the binder's read gives no pair without the table"
    );
}

/// Shows a setup's host a mount table that the binder reads and rejects, the host's own table with one more line
/// that is no record, and asserts the premise of a case on such a host: both identifier files read the values the
/// mappings file records, so `instance_and_boot` gives the recorded pair, and the binder's read, which cannot
/// check the table it read, gives none.
pub(crate) fn reject_mount_table(setup: &Setup) {
    let own = fs::read_to_string(setup.host().proc.join("thread-self/mountinfo")).unwrap();
    setup.host.table(&format!("{own}no mount record\n"));
    let recorded = setup.lock.mappings().unwrap();
    assert_eq!(
        setup.host().instance_and_boot(),
        Some((recorded.instance, recorded.boot)),
        "premise: both identifier files read the recorded values"
    );
    let shown = setup.host().mount_table();
    let shown = shown.expect("premise: the host's mount table can be read");
    assert!(
        super::identity::Mounts::of(&shown, setup.host()).is_err(),
        "premise: the binder rejects the mount table"
    );
    assert_eq!(
        setup.host().shown_instance_and_boot(),
        None,
        "premise: the binder's read gives no pair under a table it rejects"
    );
}

/// A mount over the board asset tag's file or the boot ID's refuses the restart's authority `Instance`, though the
/// covered file reads the value the mappings file records: a restart pairs no record with a file it cannot hold to
/// the running host.
#[test]
fn a_restart_authority_refuses_instance_where_a_mount_covers_the_host_s_instance_or_boot() {
    let refused = covering_tables().map(|table| {
        let setup = Setup::new();
        setup.cover(&table);
        let authority = setup.lock.restart_authority(setup.host(), record());
        authority.unwrap().map(drop)
    });
    assert_eq!(
        refused,
        [Err(AdmissionError::Instance); 2],
        "under the board asset tag's cover, then under the boot ID's"
    );
}

/// The result and the record steps of a path that runs no compare-and-swap.
fn stepped<T>(run: impl FnOnce() -> Result<T, AdmissionError>) -> Fresh {
    let (admitted, steps) = scripted(vec![], || run().map(drop));
    (admitted.map_err(FreshError::Admission), vec![], steps)
}

/// A path's or a check's name and its run over a setup.
type Run = (&'static str, fn(&mut Setup) -> Fresh);

/// The fresh path at attempt counter 0.
const FRESH: Run = ("fresh", |setup| setup.fresh(0));

/// The standby's persist under the sample record's key.
const STANDBY: Run = ("standby", |setup| {
    let key = record().pair().key;
    stepped(|| (setup.lock).persist_standby(&setup.host.host, &Placement, key))
});

/// The admission's four paths: its public read, its prepare, the fresh path and the standby's persist.
fn admission_paths() -> [Run; 4] {
    [
        ("read", |setup| {
            stepped(|| (setup.lock).admitted_binding(&setup.host.host, &Placement))
        }),
        ("prepare", |setup| stepped(|| setup.prepare())),
        FRESH,
        STANDBY,
    ]
}

/// Under the same covers the admission refuses `Instance` on its public read and on its prepare, fresh and standby
/// paths with no record step reached, no compare-and-swap run and the local record's bytes and file unchanged: the
/// refusal stands ahead of the record's write and the compare-and-swap.
#[test]
fn each_admission_path_refuses_instance_before_any_write_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    /// A path's name, its run and whether the local record's bytes and file stand as they stood.
    type Row = (&'static str, Fresh, bool);
    let paths = admission_paths();
    let mut rows: Vec<Row> = Vec::new();
    for table in covering_tables() {
        for (path, run) in paths {
            let mut setup = Setup::new();
            setup.cover(&table);
            let before = snapshot(&setup);
            let ran = run(&mut setup);
            rows.push((path, ran, snapshot(&setup) == before));
        }
    }
    let refused = |(path, _): Run| -> Row {
        let refusal = Err(FreshError::Admission(AdmissionError::Instance));
        (path, (refusal, vec![], vec![]), true)
    };
    let expected: Vec<Row> = paths.into_iter().chain(paths).map(refused).collect();
    assert_eq!(
        rows, expected,
        "each path under the board asset tag's cover, then under the boot ID's"
    );
}

/// Under the same covers the fresh records' `persist` refuses `Instance` with no record step reached and the local
/// record's bytes and file unchanged.
#[test]
fn the_fresh_records_persist_refuses_instance_before_any_write_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    /// The persist's result, its record steps and whether the local record's bytes and file stand as they stood.
    type Row = (Result<LocalRecord, AdmissionError>, Vec<RecordStep>, bool);
    let rows: [Row; 2] = covering_tables().map(|table| {
        let setup = Setup::new();
        setup.cover(&table);
        let before = snapshot(&setup);
        let key = record().pair().key;
        let persist = || fresh_records(&setup).persist(&holder(), 0, key);
        let (persisted, steps) = scripted(vec![], persist);
        (persisted, steps, snapshot(&setup) == before)
    });
    let refused: Row = (Err(AdmissionError::Instance), vec![], true);
    assert_eq!(
        rows,
        [refused.clone(), refused],
        "under the board asset tag's cover, then under the boot ID's"
    );
}

/// Under the same covers the fresh path, the standby's persist and the fresh records' persist each refuse
/// `Instance` with no host ID drawn, no record step reached and the local record's bytes and file unchanged: the
/// refusal stands ahead of the draw. Each setup holds the record of another attachment, over which an admitted run
/// draws a host ID, and a script counts the thread's entropy draws and answers each with `DRAWN`. The control rows
/// run the same paths over the same setup on a host with no cover: each draws once and writes a record whose host
/// ID, decoded from the file, is `DRAWN` byte for byte, so a draw ahead of a refusal would count. `DRAWN` holds
/// sixteen distinct bytes, so a host ID written in another order than the draw's shows.
#[test]
fn each_drawing_path_refuses_instance_ahead_of_its_host_id_draw_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    use crate::entropy::syscall_tests::counted;
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    use crate::failover::identity::Key;
    use crate::failover::record::Binding;
    const DRAWN: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    /// The binding, the key and the host ID bytes of the local record decoded from the file.
    type Stored = Result<(Binding, Key, [u8; 16]), RecordError>;
    /// A path's name, its run, the host ID draws it made and whether the local record's bytes and file stand as
    /// they stood, beside the local record behind the run.
    type Row = ((&'static str, Fresh, usize, bool), Stored);
    let paths: [Run; 3] = [
        FRESH,
        STANDBY,
        ("persist", |setup| {
            let key = record().pair().key;
            stepped(|| fresh_records(setup).persist(&holder(), 0, key))
        }),
    ];
    let observed = |cover: Option<&str>, (path, run): Run| -> Row {
        let mut setup = Setup::earlier();
        if let Some(table) = cover {
            setup.cover(table);
        }
        let before = snapshot(&setup);
        let (ran, draws) = counted(DRAWN, || run(&mut setup));
        let unchanged = snapshot(&setup) == before;
        let stored = local(&setup).map(|record| {
            let pair = record.pair();
            (record.binding().clone(), pair.key, pair.exhid.bytes())
        });
        ((path, ran, draws, unchanged), stored)
    };
    let mut rows: Vec<Row> = Vec::new();
    for table in covering_tables() {
        rows.extend(paths.map(|path| observed(Some(&table), path)));
    }
    let seeded = earlier_record();
    let refused = |(path, _): Run| -> Row {
        let refusal = Err(FreshError::Admission(AdmissionError::Instance));
        let stored = (seeded.binding().clone(), seeded.pair().key, [4; 16]);
        ((path, (refusal, vec![], vec![]), 0, true), Ok(stored))
    };
    let expected: Vec<Row> = paths.into_iter().chain(paths).map(refused).collect();
    assert_eq!(
        rows, expected,
        "each path under the board asset tag's cover, then under the boot ID's"
    );
    let (binding, key) = (record().binding().clone(), record().pair().key);
    let admitted = |(path, _): Run| -> Row {
        let order = match path {
            "fresh" => vec!["record", "cas"],
            _ => vec![],
        };
        let ran = (Ok(()), order, WRITE.to_vec());
        ((path, ran, 1, false), Ok((binding.clone(), key, DRAWN)))
    };
    assert_eq!(
        paths.map(|path| observed(None, path)),
        paths.map(admitted),
        "control: each path on a host with no cover draws once and writes the drawn record"
    );
}

/// The restart's authority, the admission on its public read and on its prepare, fresh and standby paths, and the
/// fresh records' persist, each run over a new setup whose host `world` leaves with no mount table the binder
/// takes, against the refusal each owes: `Instance` with no record step reached, no compare-and-swap run and the
/// local record's bytes and file unchanged.
fn each_owner_lock_check_refuses_instance(world: fn(&Setup)) {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    /// A check's name, its run and whether the local record's bytes and file stand as they stood.
    type Row = (&'static str, Fresh, bool);
    let [read, prepare, fresh, standby] = admission_paths();
    let checks: [Run; 6] = [
        ("restart", |setup| {
            let host = &setup.host.host;
            stepped(|| (setup.lock).restart_authority(host, record()).unwrap())
        }),
        read,
        prepare,
        fresh,
        standby,
        ("persist", |setup| {
            let key = record().pair().key;
            stepped(|| fresh_records(setup).persist(&holder(), 0, key))
        }),
    ];
    let rows = checks.map(|(check, run)| -> Row {
        let mut setup = Setup::new();
        world(&setup);
        let before = snapshot(&setup);
        let ran = run(&mut setup);
        (check, ran, snapshot(&setup) == before)
    });
    let refused = |(check, _): Run| -> Row {
        let refusal = Err(FreshError::Admission(AdmissionError::Instance));
        (check, (refusal, vec![], vec![]), true)
    };
    assert_eq!(rows, checks.map(refused));
}

/// On a host whose mount table cannot be read each owner-lock check refuses `Instance` ahead of any write,
/// though both identifier files read the values the mappings file records.
#[test]
fn each_owner_lock_check_refuses_instance_before_any_write_where_the_host_s_mount_table_cannot_be_read()
 {
    each_owner_lock_check_refuses_instance(remove_mount_table);
}

/// On a host whose mount table the binder reads and rejects each owner-lock check refuses `Instance` ahead of any
/// write, though both identifier files read the values the mappings file records: a table the binder cannot
/// check shows no pair, as a table it cannot read shows none.
#[test]
fn each_owner_lock_check_refuses_instance_before_any_write_where_the_binder_rejects_the_host_s_mount_table()
 {
    each_owner_lock_check_refuses_instance(reject_mount_table);
}

#[test]
fn each_owner_lock_check_refuses_a_mappings_record_that_other_users_can_write_before_any_write() {
    use super::binder::Unruled;
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    /// The flag is `true` when the local record matches its pre-check snapshot.
    type Row = (&'static str, Fresh, bool);
    let mode = |path: &Path, bits| fs::set_permissions(path, fs::Permissions::from_mode(bits));
    let [read, prepare, fresh, standby] = admission_paths();
    let checks: [Run; 5] = [
        read,
        prepare,
        fresh,
        standby,
        ("persist", |setup| {
            let key = record().pair().key;
            stepped(|| fresh_records(setup).persist(&holder(), 0, key))
        }),
    ];
    let ran = |bits| {
        checks.map(|(check, run)| -> Row {
            let mut setup = Setup::new();
            mode(&setup.state.join("mappings"), bits).unwrap();
            let before = snapshot(&setup);
            let ran = run(&mut setup);
            (check, ran, snapshot(&setup) == before)
        })
    };
    let refused = |(check, _): Run| -> Row {
        let refusal = Err(FreshError::Admission(AdmissionError::Volume));
        (check, (refusal, vec![], vec![]), true)
    };
    assert_eq!(ran(0o666), checks.map(refused));
    let admitted = ran(0o600).map(|(check, (ran, ..), _)| (check, ran));
    assert_eq!(admitted, checks.map(|(check, _)| (check, Ok(()))));

    let setup = Setup::new();
    let named = setup.state.join("mappings");
    let owner = super::fixture::euid();
    let restart = || match setup.lock.restart_authority(setup.host(), record()) {
        Ok(authority) => Ok(authority.map(drop)),
        Err(super::MappingsError::Io(error)) => Err(Unruled::of(&error).cloned()),
        Err(other) => panic!("{other:?}"),
    };
    let unruled = |mode| {
        let path = named.clone();
        Err(Some(Unruled { path, owner, mode }))
    };
    mode(&setup.state, 0o755).unwrap();
    mode(&named, 0o666).unwrap();
    let before = snapshot(&setup);
    assert_eq!(
        restart(),
        unruled(0o666),
        "mode 0666 in a directory of 0755"
    );
    mode(&named, 0o600).unwrap();
    assert_eq!(restart(), Ok(Ok(())), "mode 0600 in a directory of 0755");
    let stand_in = setup.root.join("overflowuid");
    fs::write(&stand_in, format!("{owner}\n")).unwrap();
    super::lock::STAND_IN_OVERFLOW.set(Some(stand_in));
    let unmapped = restart();
    super::lock::STAND_IN_OVERFLOW.set(None);
    assert_eq!(
        unmapped,
        unruled(0o600),
        "an owner that reads as the overflow user"
    );
    assert_eq!(snapshot(&setup), before);
}

/// Under a mount over the board asset tag's file or the boot ID's each check's refusal keeps its place among the
/// refusals beside it. The restart's authority refuses `Instance` where its mappings file is gone, and not with
/// the file's read error. The admission's binding, through the public read, and the fresh records' persist refuse
/// `Instance` ahead of the instance metadata, which panics when a run reaches it. The fresh records' persist
/// refuses `StateDirectory`, and not `Instance`, for a state directory of mode 0750. But for the metadata, the
/// case reads which refusal a check returns and not whether the check made the read whose refusal lost.
#[test]
fn each_owner_lock_check_keeps_its_place_among_its_checks_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    /// A check's refusal, or the words for the mappings file's read error where the check returned that.
    type Ran = Result<Result<(), AdmissionError>, &'static str>;
    /// A check's name, the refusal it owes and its run.
    type Check = (&'static str, AdmissionError, fn(&Setup) -> Ran);
    let instance = AdmissionError::Instance;
    let checks: [Check; 4] = [
        ("the restart, with no mappings file", instance, |setup| {
            fs::remove_file(setup.state.join("mappings")).unwrap();
            let authority = (setup.lock).restart_authority(setup.host(), record());
            match authority {
                Ok(authority) => Ok(authority.map(drop)),
                Err(_) => Err("the mappings file's read error came back in the refusal's place"),
            }
        }),
        ("the admission's read", instance, |setup| {
            let read = (setup.lock).admitted_binding(setup.host(), &Unreached);
            Ok(read.map(drop))
        }),
        ("the fresh records' persist", instance, |setup| {
            let mut records = super::authority::FreshRecords {
                metadata: &Unreached,
                ..fresh_records(setup)
            };
            Ok(records.persist(&holder(), 0, record().pair().key).map(drop))
        }),
        (
            "the fresh records' persist, in a state directory of mode 0750",
            AdmissionError::StateDirectory,
            |setup| {
                fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o750)).unwrap();
                let persisted = fresh_records(setup).persist(&holder(), 0, record().pair().key);
                Ok(persisted.map(drop))
            },
        ),
    ];
    let mut rows: Vec<(&str, Ran)> = Vec::new();
    for table in covering_tables() {
        for (check, _, run) in checks {
            let setup = Setup::new();
            setup.cover(&table);
            rows.push((check, run(&setup)));
        }
    }
    let owed = |(check, refusal, _): Check| (check, Ok(Err(refusal)));
    let expected: Vec<(&str, Ran)> = checks.into_iter().chain(checks).map(owed).collect();
    assert_eq!(
        rows, expected,
        "each check under the board asset tag's cover, then under the boot ID's"
    );
}

#[test]
fn an_attach_authority_is_built_by_the_preparation_and_the_restart_alone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut found, mut taken) = (Vec::new(), Vec::new());
    let (mut admissions, mut named) = (Vec::new(), Vec::new());
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if !name.ends_with("_tests") && name != "tests" {
                    dirs.push(path);
                }
                continue;
            }
            if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "tests.rs" {
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            let mut production = String::new();
            let mut rest = source.as_str();
            while let Some(at) = rest.find("#[cfg(test)]\nmod ") {
                production.push_str(&rest[..at]);
                let module = &rest[at..];
                let line = module.find('\n').unwrap() + 1;
                let declared = line + module[line..].find('\n').unwrap_or(module.len() - line);
                if module[line..declared].trim_end().ends_with(';') {
                    rest = &module[declared..];
                } else {
                    rest = "";
                }
            }
            production.push_str(rest);
            let flat: String = production.chars().filter(|c| !c.is_whitespace()).collect();
            let file = path
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            for pattern in [
                "AttachAuthority{",
                "Self{record",
                "Self{mapped",
                ".restart_authority(",
                "AttachAuthority::of(",
            ] {
                let own = !pattern.starts_with("Self{") || file == "bind/authority.rs";
                for _ in flat.matches(pattern).filter(|_| own) {
                    found.push((file.clone(), pattern));
                }
            }
            for by_value in [
                ":AttachAuthority,",
                ":AttachAuthority)",
                ":(AttachAuthority,",
            ] {
                for (at, _) in flat.match_indices(by_value) {
                    let before = &flat[..at];
                    let holder = ["fn", "struct"]
                        .into_iter()
                        .filter_map(|keyword| Some((before.rfind(keyword)?, keyword.len())))
                        .max()
                        .map_or("", |(start, length)| &before[start + length..]);
                    let holder = holder.split(['(', '<', '{']).next().unwrap();
                    taken.push((file.clone(), holder.to_owned()));
                }
            }
            for pattern in [
                "structFreshAdmission{",
                "implFreshAdmission{",
                "FreshAdmission{authority,config}",
                "Result<FreshAdmission,SpdkAttachError>",
                "admitted:FreshAdmission,",
                "(admission,reach):(FreshAdmission,Reach)",
                "{ConnectError,Connected,FreshAdmission,",
                "Option<FreshAdmission>",
                "Admission(FreshAdmission)",
                "Fresh(FreshAdmission)",
                "Fresh(FreshAdmission{authority,..})",
                "{ConnectError,FreshAdmission,SingleConnected}",
            ] {
                for _ in flat.matches(pattern) {
                    admissions.push((file.clone(), pattern));
                }
            }
            for _ in flat.matches("FreshAdmission") {
                named.push(file.clone());
            }
        }
    }
    found.sort();
    let expected = [
        ("bind/authority.rs", "AttachAuthority{"),
        ("bind/authority.rs", "AttachAuthority{"),
        ("bind/authority.rs", "AttachAuthority{"),
        ("bind/authority.rs", "AttachAuthority{"),
        ("bind/authority.rs", "Self{record"),
        ("storage/device/spdk/disk.rs", ".restart_authority("),
    ];
    let expected: Vec<(String, &str)> = expected
        .iter()
        .map(|(file, pattern)| (file.to_string(), *pattern))
        .collect();
    assert_eq!(
        found, expected,
        "the struct, its impl, the preparation's and the restart's literal, the test build's constructor and the driver's one call"
    );
    taken.sort();
    let driver = "storage/device/spdk/disk.rs".to_owned();
    let connect = "storage/device/spdk/connect.rs".to_owned();
    let lent = "storage/device/spdk/drive.rs".to_owned();
    assert_eq!(
        taken,
        [
            (connect.clone(), "FreshAdmission".to_owned()),
            (connect.clone(), "of".to_owned()),
            (connect, "opened".to_owned()),
            (driver.clone(), "attach_single_fresh".to_owned()),
            (driver.clone(), "connect_admitted".to_owned()),
            (driver.clone(), "install".to_owned()),
            (driver.clone(), "set_authority".to_owned()),
            (driver, "single_authority".to_owned()),
            (lent, "installed".to_owned())
        ],
        "the functions and the struct outside tests that take an authority by value or give one: the fresh \
         admission and its opening, the connects under one, the \
         install on a withheld attachment, which compiles for tests and under the lab cfg alone, the test \
         build's setter, the single-reach fresh path's second read and the install on a leased range"
    );
    let withheld = fs::read_to_string(root.join("storage/device/spdk/disk.rs")).unwrap();
    let (ahead, _) = withheld
        .split_once("\n    pub(super) fn install(\n")
        .expect("the driver's install");
    let attribute = ahead
        .rfind("\nimpl")
        .and_then(|at| ahead[..at].rsplit('\n').next())
        .expect("the impl block that holds the install");
    assert!(
        attribute.starts_with("#[cfg(any(test, ") && attribute.ends_with("))]"),
        "the impl block that holds the install stands under a cfg of the test build and one more name: {attribute}"
    );
    assert_eq!(
        withheld.matches("fn install(").count(),
        1,
        "the driver declares one install"
    );
    admissions.sort();
    let fencer = "host/fencer.rs";
    let spdk = "storage/device/spdk/connect.rs";
    let pending = "storage/device/spdk/withheld.rs";
    let holders = [
        (fencer, "Admission(FreshAdmission)"),
        (fencer, "Option<FreshAdmission>"),
        (fencer, "Result<FreshAdmission,SpdkAttachError>"),
        (fencer, "{ConnectError,FreshAdmission,SingleConnected}"),
        (spdk, "Fresh(FreshAdmission)"),
        (spdk, "Fresh(FreshAdmission{authority,..})"),
        (spdk, "FreshAdmission{authority,config}"),
        (spdk, "FreshAdmission{authority,config}"),
        (spdk, "Result<FreshAdmission,SpdkAttachError>"),
        (spdk, "Result<FreshAdmission,SpdkAttachError>"),
        (spdk, "Result<FreshAdmission,SpdkAttachError>"),
        (spdk, "Result<FreshAdmission,SpdkAttachError>"),
        (spdk, "admitted:FreshAdmission,"),
        (spdk, "implFreshAdmission{"),
        (spdk, "structFreshAdmission{"),
        (pending, "(admission,reach):(FreshAdmission,Reach)"),
        (pending, "Result<FreshAdmission,SpdkAttachError>"),
        (pending, "{ConnectError,Connected,FreshAdmission,"),
    ];
    let holders: Vec<(String, &str)> = holders
        .iter()
        .map(|(file, pattern)| (file.to_string(), *pattern))
        .collect();
    assert_eq!(
        admissions, holders,
        "the fresh admission outside tests: the fencer's kept value, its admission's return and the connector's \
         argument, in the connect module the type, the admissions of a whole volume and of a lent range that build it \
         and the connects that take it, and the admission and the install of a withheld attachment"
    );
    named.sort();
    let files: Vec<String> = holders.iter().map(|(file, _)| file.clone()).collect();
    assert_eq!(
        named, files,
        "every place that names the fresh admission is one of the holders"
    );
    let connect = fs::read_to_string(root.join(spdk)).unwrap();
    assert!(
        connect.contains(
            "pub struct FreshAdmission {\n    authority: crate::bind::AttachAuthority,\n    config: SpdkConfig,\n}"
        ),
        "the admission's fields are private to the connect module"
    );
    assert!(
        connect.contains("pub struct Compared(());")
            && connect.contains("    #[cfg(test)]\n    pub(crate) fn assumed() -> Self {"),
        "the single-reach connect's witness is built in the connect module, and by tests"
    );
    let authority = fs::read_to_string(root.join("bind/authority.rs")).unwrap();
    assert!(
        authority.contains("    #[cfg(test)]\n    pub(crate) fn of(record: LocalRecord, mapped: NvmeBinding) -> Self {"),
        "the constructor that takes any record and entry stands in the test build alone"
    );
    assert!(
        authority.contains("pub(crate) struct AttachAuthority {\n    record: LocalRecord,\n")
            && authority.contains("\n    mapped: NvmeBinding,\n}"),
        "the authority's fields are private to this module"
    );
    let disk = fs::read_to_string(root.join("storage/device/spdk/disk.rs")).unwrap();
    assert!(
        disk.contains("\n    fn connect_admitted(\n"),
        "the connect under an authority is private to the driver"
    );
    assert!(
        disk.contains("    #[cfg(test)]\n    pub(crate) fn set_authority(&mut self, authority: AttachAuthority) {"),
        "the driver's setter of an authority stands in the test build alone"
    );
}

pub(super) fn unwritten(entry: LocalEntry, step: LocalStep, errno: i32) -> AdmissionError {
    unwritten_by(entry, step, IoCause::Os(errno))
}

pub(super) fn unwritten_by(entry: LocalEntry, step: LocalStep, cause: IoCause) -> AdmissionError {
    AdmissionError::DurableWrite(Unwritten { entry, step, cause })
}

fn failed_at(step: RecordStep) -> LocalStep {
    match step {
        RecordStep::Create | RecordStep::Write | RecordStep::Link => LocalStep::Write,
        RecordStep::FileSync | RecordStep::DirectoryOpen | RecordStep::DirectorySync => {
            LocalStep::Sync
        }
        RecordStep::Rename => LocalStep::Rename,
        other => panic!("no step of a local write: {other:?}"),
    }
}

pub(crate) fn marker_path(setup: &Setup, record: &LocalRecord) -> PathBuf {
    setup.state.join(super::authority::refusal_name(
        record.binding(),
        record.pair().key.incarnation(),
    ))
}

/// A marker's file name stays stable across releases, so a marker an earlier build wrote still refuses.
#[test]
fn the_refusal_marker_name_is_stable() {
    assert_eq!(
        super::authority::refusal_name(record().binding(), record().pair().key.incarnation()),
        "authority-refused-72e3efb853a82d9dae7c93ba4a9e299f5b401c038022d432b7ac05e53fb0b280"
    );
}

pub(crate) fn fresh_records(setup: &Setup) -> super::authority::FreshRecords<'_> {
    super::authority::FreshRecords {
        lock: &setup.lock,
        host: &setup.host.host,
        metadata: &Placement,
        binding: record().binding().clone(),
        key: record().pair().key,
    }
}

/// A setup seeded with the fresh owner's record under the key of entry 0, the one key the volume record admits for a
/// fresh owner's first pair, beside the assignment its issuer signs for entry 0, which carries incarnation 1, so a
/// connect admits the record.
pub(crate) fn owner_setup() -> Setup {
    owner_setup_observing(Some(false))
}

pub(crate) fn owner_setup_observing(delete_on_termination: Option<bool>) -> Setup {
    let setup = Setup::seeded(&crate::failover::fresh::tests::local_record());
    let path = setup.state.join("assignment");
    fs::remove_file(&path).unwrap();
    let assignment = Assignment {
        incarnation: crate::failover::fresh::tests::local_record()
            .pair()
            .key
            .incarnation(),
        delete_on_termination,
        ..sample()
    };
    private(&path, &assignment.sign(&HOST_KEY).unwrap());
    setup
}

/// The adapter of [`owner_setup`]'s record, which draws a new record under entry 0's key.
pub(crate) fn owner_records(setup: &Setup) -> super::authority::FreshRecords<'_> {
    super::authority::FreshRecords {
        key: crate::failover::fresh::tests::local_record().pair().key,
        ..fresh_records(setup)
    }
}

#[test]
fn a_local_record_written_under_a_umask_that_clears_the_owner_s_write_bit_is_one_its_reader_loads()
{
    use crate::failover::restart::LocalSource;
    super::fixture::in_own_working_directory(|| {
        let mut setup = owner_setup();
        let record = crate::failover::fresh::tests::local_record();
        fs::remove_file(setup.state.join("authority")).unwrap();
        assert_eq!(
            setup.lock.local(),
            Err(crate::failover::restart::Local::Absent),
            "premise: the state directory holds no record ahead of the write"
        );
        // SAFETY: `umask` takes the mask by value and always returns the previous mask.
        let before = unsafe { libc::umask(0o277) };
        let plain = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(setup.state.join("plain"))
            .and_then(|file| file.metadata())
            .map(|meta| meta.mode() & 0o777);
        let written = setup.lock.persist_local(&record);
        // SAFETY: `umask` takes `before` by value and restores the mask in effect before `umask(0o277)`.
        unsafe { libc::umask(before) };
        assert_eq!(
            plain.ok(),
            Some(0o400),
            "premise: a plain create of mode 0600 under the umask 0277 takes its mode from the umask"
        );
        fs::remove_file(setup.state.join("plain")).unwrap();
        let mode = fs::metadata(setup.state.join("authority")).map(|meta| meta.mode() & 0o777);
        assert_eq!(
            (written, mode.ok(), setup.lock.local()),
            (Ok(()), Some(0o600), Ok(record)),
            "(the write, the record's mode, the read)"
        );
    });
}

#[test]
fn refusal_marker_blocks_delayed_unknown_bump_rerun_and_post_fb_restart() {
    use crate::failover::fresh::tests::{self, Card, Log};
    use crate::failover::fresh::{Check, Refusals};
    use crate::failover::restart;
    use crate::storage::store::Key;
    use crate::storage::store::sim::Arm;
    use crate::storage::store_tests::{client, shard};
    for post_fb in [false, true] {
        let setup = owner_setup();
        let original = fs::read(setup.state.join("authority")).unwrap();
        let store = tests::store(tests::shard_record(0), tests::volume_record());
        if !post_fb {
            (0..3).for_each(|_| store.schedule(Arm::Pass));
            tests::lose_first_bump(&store, Arm::Hold);
        }
        let log = Log::default();
        let mut card = Card::new(&log);
        if post_fb {
            card.fail = Some("write");
        }
        let refused = {
            let mut local = owner_records(&setup);
            tests::fresh_of(shard(), tests::holder())
                .run(
                    &mut client(&store),
                    &mut tests::plane(),
                    &mut local,
                    &mut card,
                    &mut Refusals::default(),
                )
                .unwrap_err()
        };
        assert!(matches!(
            refused.check,
            Check::Bump(crate::storage::store::StoreError::Unknown) | Check::Write(_)
        ));
        assert_eq!(fs::read(setup.state.join("authority")).unwrap(), original);
        assert_eq!(
            LocalRecord::decode(&fs::read(marker_path(&setup, &tests::local_record())).unwrap()),
            Ok(tests::local_record())
        );
        let before = log.borrow().clone();
        let mut local = owner_records(&setup);
        let again = tests::fresh_of(shard(), tests::holder())
            .run(
                &mut client(&store),
                &mut tests::plane(),
                &mut local,
                &mut card,
                &mut Refusals::default(),
            )
            .unwrap_err();
        assert_eq!(
            again.check,
            if post_fb {
                Check::Restart
            } else {
                Check::Persist(AdmissionError::Retained)
            }
        );
        let rerun_request = again.retirement(shard(), tests::holder().volume);
        assert_eq!(rerun_request.is_some(), !post_fb);
        if !post_fb {
            assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 1);
            store.release();
        }
        let restarted = restart::tests::restart_of(shard(), tests::holder())
            .run(&mut client(&store), &local, &mut card)
            .unwrap_err();
        assert_eq!(
            restarted.check,
            restart::Check::Local(restart::Local::Retained)
        );
        assert_eq!(*log.borrow(), before);
        let current = client(&store)
            .read::<crate::failover::records::ShardRecord>(Key::Shard(shard()))
            .unwrap();
        assert_eq!(current.value().attempts, 1);
        assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), 2);
        let request = refused.retirement(shard(), tests::holder().volume).unwrap();
        assert!(request.admit(current.value()).is_ok());
        if let Some(rerun_request) = rerun_request {
            assert!(
                rerun_request.admit(current.value()).is_ok(),
                "the rerun's request admits the late commit of the held bump"
            );
        }
    }
}

#[test]
fn a_refusal_marker_that_cannot_be_written_reports_the_retention_and_removes_the_local_record() {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::{self, Card, Log};
    use crate::failover::fresh::{Check, Refusals};
    use crate::failover::restart::Failed;
    use crate::storage::store_tests::{client, shard};
    for step in WRITE {
        let setup = owner_setup();
        let store = tests::store(tests::shard_record(0), tests::volume_record());
        let log = Log::default();
        let mut card = Card::new(&log);
        card.fail = Some("write");
        let landed = matches!(step, RecordStep::DirectoryOpen | RecordStep::DirectorySync);
        let mut outcomes = vec![(step, Scripted::Pass), (step, Scripted::Errno(libc::EIO))];
        if landed {
            outcomes.push((step, Scripted::Errno(libc::EIO)));
        }
        SCRIPT.set(Some(Script {
            outcomes,
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
        let mut monitor = Refusals::default();
        let authority = setup.state.join("authority");
        let mut local = owner_records(&setup);
        let refused = tests::fresh_of(shard(), tests::holder())
            .run(
                &mut client(&store),
                &mut tests::plane(),
                &mut local,
                &mut card,
                &mut monitor,
            )
            .unwrap_err();
        let script = SCRIPT.take().unwrap();
        let renames = (script.reached.iter())
            .filter(|(at, _)| *at == RecordStep::Rename)
            .count();
        assert_eq!(
            renames,
            match step {
                RecordStep::DirectoryOpen | RecordStep::DirectorySync => 3,
                RecordStep::Rename => 2,
                _ => 1,
            },
            "{step:?}: a marker that landed is staged and renamed a second time, so the row's last fault \
             falls in the second marker write and none in the local record's removal"
        );
        let bumped = crate::failover::retire::Target {
            attempts: 1,
            ..crate::failover::retire::Target::of(&tests::shard_record(0))
        };
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (
                Check::Retention {
                    original: Box::new(Check::Write(Failed(None))),
                    error: unwritten(LocalEntry::Refusal, failed_at(step), libc::EIO),
                },
                Some(bumped)
            ),
            "{step:?}"
        );
        assert_eq!(
            (monitor.before_commands, monitor.before_fb, monitor.after_fb),
            (0, 0, 1)
        );
        assert_eq!(
            log.borrow().as_slice(),
            ["host", "register", "acquire", "report", "look", "write"]
        );
        assert!(!authority.exists());
        let before = log.borrow().clone();
        let restarted = crate::failover::restart::tests::restart_of(shard(), tests::holder())
            .run(&mut client(&store), &local, &mut card)
            .unwrap_err();
        assert_eq!(
            (restarted.check, restarted.flip),
            (
                crate::failover::restart::Check::Local(crate::failover::restart::Local::Absent),
                None
            ),
            "{step:?}"
        );
        assert_eq!(*log.borrow(), before);
        let current = client(&store)
            .read::<crate::failover::records::ShardRecord>(crate::storage::store::Key::Shard(
                shard(),
            ))
            .unwrap();
        assert_eq!(current.value().attempts, 1);
        drop(local);
        assert_eq!(
            marker_path(&setup, &tests::local_record()).exists(),
            landed,
            "{step:?}"
        );
        let rerun =
            owner_records(&setup).persist(&tests::holder(), 0, tests::local_record().pair().key);
        if landed {
            assert_eq!(rerun, Err(AdmissionError::Retained), "{step:?}");
        } else {
            assert!(rerun.is_ok(), "{step:?}: {rerun:?}");
        }
    }
}

/// What a fresh run whose activation write fails leaves under the scripted record steps, and what the restart
/// behind it returns.
struct MarkerFault {
    refused: crate::failover::fresh::Refused,
    failed: Vec<RecordStep>,
    /// For each `RecordStep::Rename`, `renamed` identifies which paths changed inode observations: the local
    /// record, the marker, both, or neither.
    renamed: Vec<&'static str>,
    /// `behind` starts after the first step that returned `Scripted::Errno`.
    behind: Vec<RecordStep>,
    record: bool,
    marker: bool,
    restarted: Option<(
        crate::failover::restart::Check,
        Option<crate::failover::retire::Target>,
    )>,
    restart_commands: usize,
    attempts: u32,
}

fn marker_fault(outcomes: Vec<(RecordStep, Scripted)>) -> MarkerFault {
    marker_fault_acting(outcomes, |_| {})
}

/// `marker_fault_acting` calls `act` ahead of each record step of the fresh run and drops it before the restart
/// runs.
fn marker_fault_acting(
    outcomes: Vec<(RecordStep, Scripted)>,
    mut act: impl FnMut(RecordStep) + 'static,
) -> MarkerFault {
    use crate::failover::fresh::Refusals;
    use crate::failover::fresh::tests::{self, Card, Log};
    use crate::failover::restart::LocalSource;
    use crate::storage::store_tests::{client, shard};
    let setup = owner_setup();
    let store = tests::store(tests::shard_record(0), tests::volume_record());
    let log = Log::default();
    let mut card = Card::new(&log);
    card.fail = Some("write");
    let names = [
        setup.state.join("authority"),
        marker_path(&setup, &tests::local_record()),
    ];
    let look = move || {
        names
            .clone()
            .map(|name| fs::symlink_metadata(name).ok().map(|meta| meta.ino()))
    };
    let looks = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (seen, looking) = (std::rc::Rc::clone(&looks), look.clone());
    let observe = move |step| {
        seen.borrow_mut().push(looking());
        act(step);
    };
    let local = &mut owner_records(&setup);
    let (refused, reached) = scripted_run(&outcomes, observe, || {
        tests::fresh_of(shard(), tests::holder())
            .run(
                &mut client(&store),
                &mut tests::plane(),
                local,
                &mut card,
                &mut Refusals::default(),
            )
            .unwrap_err()
    });
    looks.borrow_mut().push(look());
    let looks = looks.take();
    let record = local.local() != Err(crate::failover::restart::Local::Absent);
    let before = log.borrow().len();
    let restarted = crate::failover::restart::tests::restart_of(shard(), tests::holder())
        .run(&mut client(&store), local, &mut card)
        .map(drop)
        .err();
    let errno = |outcome: &Option<Scripted>| matches!(outcome, Some(Scripted::Errno(_)));
    let first = reached.iter().position(|(_, outcome)| errno(outcome));
    MarkerFault {
        refused,
        failed: (reached.iter())
            .filter(|(_, outcome)| errno(outcome))
            .map(|(step, _)| *step)
            .collect(),
        renamed: (reached.iter().enumerate())
            .filter(|(_, (step, _))| *step == RecordStep::Rename)
            .map(|(at, _)| {
                let [record, marker] = [0, 1].map(|name| looks[at][name] != looks[at + 1][name]);
                match (record, marker) {
                    (true, false) => "the local record",
                    (false, true) => "the marker",
                    (false, false) => "neither",
                    (true, true) => "both",
                }
            })
            .collect(),
        behind: first.map_or(Vec::new(), |at| {
            reached[at + 1..].iter().map(|(step, _)| *step).collect()
        }),
        record,
        marker: marker_path(&setup, &tests::local_record()).exists(),
        restarted: restarted.map(|refused| (refused.check, refused.flip)),
        restart_commands: log.borrow().len() - before,
        attempts: tests::shard_now(&store).attempts,
    }
}

fn bumped() -> crate::failover::retire::Target {
    let read = crate::failover::fresh::tests::shard_record(0);
    crate::failover::retire::Target {
        attempts: 1,
        ..crate::failover::retire::Target::of(&read)
    }
}

/// The fresh run retries the marker write after directory step `step` fails.
#[track_caller]
fn written_once_more(step: RecordStep, fault: MarkerFault) {
    use crate::failover::fresh::Check;
    use crate::failover::restart::{self, Failed, Local};
    assert_eq!(
        (fault.refused.check, fault.refused.flip),
        (Check::Write(Failed(None)), Some(bumped())),
        "{step:?}"
    );
    assert_eq!(
        (fault.failed, fault.renamed, fault.behind),
        (
            vec![step],
            vec!["the local record", "the marker", "the marker"],
            WRITE.to_vec()
        ),
        "{step:?}: (the failed step, the name whose inode each rename changed, the steps behind the failed \
         one)"
    );
    assert_eq!((fault.record, fault.marker), (true, true), "{step:?}");
    assert_eq!(
        (fault.restarted, fault.restart_commands, fault.attempts),
        (
            Some((restart::Check::Local(Local::Retained), Some(bumped()))),
            0,
            1
        ),
        "{step:?}"
    );
}

#[test]
fn a_marker_that_landed_ahead_of_a_failed_directory_step_is_written_once_more() {
    for step in [RecordStep::DirectoryOpen, RecordStep::DirectorySync] {
        let fault = marker_fault(vec![
            (step, Scripted::Pass),
            (step, Scripted::Errno(libc::EIO)),
        ]);
        written_once_more(step, fault);
    }
}

type MarkerReads = std::rc::Rc<std::cell::RefCell<Vec<bool>>>;

fn marker_reads(refused: usize) -> (MarkerReads, impl FnMut(RecordStep) + 'static) {
    let record = crate::failover::fresh::tests::local_record();
    let name = super::authority::refusal_name(record.binding(), record.pair().key.incarnation());
    let stand_in = super::behind_open_tests::StandIn::not_found("read", &name, refused);
    let reads = MarkerReads::default();
    let seen = std::rc::Rc::clone(&reads);
    (reads, move |_| {
        let asked = stand_in.asked_of(&name).into_iter();
        let payload = asked.filter(|(operation, _)| *operation == "read");
        *seen.borrow_mut() = payload.map(|(_, failed)| failed).collect();
    })
}

#[test]
fn a_landed_marker_s_second_write_follows_the_check_that_found_it_with_no_later_read_of_the_marker()
{
    for step in [RecordStep::DirectoryOpen, RecordStep::DirectorySync] {
        let (reads, act) = marker_reads(1);
        let outcomes = vec![(step, Scripted::Pass), (step, Scripted::Errno(libc::EIO))];
        let fault = marker_fault_acting(outcomes, act);
        assert_eq!(
            *reads.borrow(),
            [false],
            "{step:?}: whether each read of the marker's bytes in the fresh run failed: one read, at the \
             check behind the failed step, where the stand-in refuses a second"
        );
        written_once_more(step, fault);
    }
}

#[test]
fn a_landed_marker_whose_read_is_refused_gets_no_second_write_and_the_local_record_is_removed() {
    use crate::failover::fresh::Check;
    use crate::failover::restart::{self, Failed, Local};
    for step in [RecordStep::DirectoryOpen, RecordStep::DirectorySync] {
        let (reads, act) = marker_reads(0);
        let outcomes = vec![(step, Scripted::Pass), (step, Scripted::Errno(libc::EIO))];
        let fault = marker_fault_acting(outcomes, act);
        assert_eq!(
            *reads.borrow(),
            [true],
            "{step:?}: whether each read of the marker's bytes in the fresh run failed: the check behind \
             the failed step is refused at its read"
        );
        assert_eq!(
            (fault.refused.check, fault.refused.flip),
            (
                Check::Retention {
                    original: Box::new(Check::Write(Failed(None))),
                    error: unwritten(LocalEntry::Refusal, failed_at(step), libc::EIO),
                },
                Some(bumped())
            ),
            "{step:?}: the retention's error is the first write's, where the refused read's is \
             RecordCodec(Length)"
        );
        assert_eq!(
            (fault.failed, fault.renamed, fault.behind),
            (
                vec![step],
                vec!["the local record", "the marker"],
                vec![
                    RecordStep::Unlink,
                    RecordStep::DirectoryOpen,
                    RecordStep::DirectorySync
                ]
            ),
            "{step:?}: no second write runs, and the steps behind the failed one are the local record's \
             removal"
        );
        assert_eq!((fault.record, fault.marker), (false, true), "{step:?}");
        assert_eq!(
            (fault.restarted, fault.restart_commands, fault.attempts),
            (Some((restart::Check::Local(Local::Absent), None)), 0, 1),
            "{step:?}"
        );
    }
}

#[test]
fn a_retention_whose_second_marker_write_fails_returns_the_first_attempt_s_error() {
    use crate::failover::fresh::LocalRecords;
    let setup = owner_setup();
    let record = crate::failover::fresh::tests::local_record();
    let marker = marker_path(&setup, &record);
    owner_records(&setup).retain_refusal(&record).unwrap();
    let (reads, act) = marker_reads(0);
    let outcomes = [(RecordStep::Create, Scripted::Errno(libc::EIO))];
    let (retained, reached) = scripted_run(&outcomes, act, || {
        owner_records(&setup).retain_refusal(&record)
    });
    assert_eq!(
        *reads.borrow(),
        [true, false],
        "whether each read of the marker's bytes failed: the first check is refused at its read, and the \
         second check reads the marker"
    );
    assert_eq!(
        retained,
        Err(AdmissionError::RecordCodec(RecordError::Length)),
        "the retention returns the first check's error, where the second write's is DurableWrite"
    );
    assert_eq!(
        reached,
        [
            (RecordStep::Create, Some(Scripted::Errno(libc::EIO))),
            (RecordStep::Unlink, None),
            (RecordStep::DirectoryOpen, None),
            (RecordStep::DirectorySync, None),
        ],
        "the second write fails at its create, and the local record's removal follows"
    );
    assert_eq!(
        (
            fs::read(&marker)
                .ok()
                .map(|bytes| LocalRecord::decode(&bytes)),
            setup.state.join("authority").exists()
        ),
        (Some(Ok(record)), false),
        "(the marker, the local record)"
    );
}

#[test]
fn a_failed_retention_reads_by_the_step_its_marker_write_and_its_removal_failed_at() {
    use crate::failover::fresh::{Check, tests};
    use crate::failover::restart::{self, Failed, Local};
    use RecordStep::{Create, DirectoryOpen, DirectorySync, Unlink};
    let bumped = crate::failover::retire::Target {
        attempts: 1,
        ..crate::failover::retire::Target::of(&tests::shard_record(0))
    };
    let io = Scripted::Errno(libc::EIO);
    let rows = [
        (
            "the marker landed, its second write failed and the unlink failed",
            vec![
                (DirectorySync, Scripted::Pass),
                (DirectorySync, io),
                (DirectorySync, io),
                (Unlink, io),
            ],
            [&WRITE[..], &[Unlink]].concat(),
            (true, true),
            (restart::Check::Local(Local::Retained), Some(bumped)),
            (LocalEntry::Authority, LocalStep::Removal),
        ),
        (
            "the marker landed, its second write failed at its create and the removal passed",
            vec![
                (DirectorySync, Scripted::Pass),
                (DirectorySync, io),
                (Create, Scripted::Pass),
                (Create, Scripted::Pass),
                (Create, io),
            ],
            vec![Create, Unlink, DirectoryOpen, DirectorySync],
            (false, true),
            (restart::Check::Local(Local::Absent), None),
            (LocalEntry::Refusal, LocalStep::Sync),
        ),
        (
            "no marker landed and the removal's directory open failed behind its unlink",
            vec![
                (Create, Scripted::Pass),
                (Create, io),
                (DirectoryOpen, Scripted::Pass),
                (DirectoryOpen, io),
            ],
            vec![Unlink, DirectoryOpen],
            (false, false),
            (restart::Check::Local(Local::Absent), None),
            (LocalEntry::Authority, LocalStep::Removal),
        ),
        (
            "no marker landed and the removal's directory sync failed behind its unlink",
            vec![
                (Create, Scripted::Pass),
                (Create, io),
                (DirectorySync, Scripted::Pass),
                (DirectorySync, io),
            ],
            vec![Unlink, DirectoryOpen, DirectorySync],
            (false, false),
            (restart::Check::Local(Local::Absent), None),
            (LocalEntry::Authority, LocalStep::Removal),
        ),
    ];
    for (name, outcomes, behind, stands, restarted, (entry, step)) in rows {
        let scripted: Vec<RecordStep> = (outcomes.iter())
            .filter(|(_, outcome)| *outcome == io)
            .map(|(step, _)| *step)
            .collect();
        let fault = marker_fault(outcomes);
        assert_eq!(
            (fault.refused.check, fault.refused.flip),
            (
                Check::Retention {
                    original: Box::new(Check::Write(Failed(None))),
                    error: unwritten(entry, step, libc::EIO),
                },
                Some(bumped)
            ),
            "{name}"
        );
        assert_eq!(fault.failed, scripted, "{name}");
        assert_eq!(
            fault.behind, behind,
            "{name}: the steps behind the first marker write's failed step"
        );
        assert_eq!((fault.record, fault.marker), stands, "{name}");
        assert_eq!(
            (fault.restarted, fault.restart_commands, fault.attempts),
            (Some(restarted), 0, 1),
            "{name}"
        );
    }
}

#[test]
fn a_failed_retention_whose_removal_also_fails_keeps_the_local_record_and_the_restart_runs() {
    use crate::failover::fresh::tests::{self, Card, Log};
    use crate::failover::fresh::{Check, Refusals};
    use crate::failover::restart::{self, Failed, LocalSource};
    use crate::storage::store_tests::{client, shard};
    let setup = owner_setup();
    let store = tests::store(tests::shard_record(0), tests::volume_record());
    let log = Log::default();
    let mut card = Card::new(&log);
    card.fail = Some("write");
    card.on = Some((
        "write",
        Box::new(|| {
            SCRIPT.set(Some(Script {
                outcomes: vec![
                    (RecordStep::Create, Scripted::Errno(libc::EROFS)),
                    (RecordStep::Unlink, Scripted::Errno(libc::EROFS)),
                ],
                reached: vec![],
                observe: Box::new(|_| {}),
            }));
        }),
    ));
    let refused = {
        let mut local = owner_records(&setup);
        tests::fresh_of(shard(), tests::holder())
            .run(
                &mut client(&store),
                &mut tests::plane(),
                &mut local,
                &mut card,
                &mut Refusals::default(),
            )
            .unwrap_err()
    };
    let script = SCRIPT.take().unwrap();
    let bumped = crate::failover::retire::Target {
        attempts: 1,
        ..crate::failover::retire::Target::of(&tests::shard_record(0))
    };
    assert_eq!(
        (refused.check.clone(), refused.flip),
        (
            Check::Retention {
                original: Box::new(Check::Write(Failed(None))),
                error: unwritten(LocalEntry::Authority, LocalStep::Removal, libc::EROFS),
            },
            Some(bumped)
        )
    );
    let failed: Vec<RecordStep> = (script.reached.iter())
        .filter(|(_, outcome)| matches!(outcome, Some(Scripted::Errno(_))))
        .map(|(step, _)| *step)
        .collect();
    assert_eq!(
        failed,
        [RecordStep::Create, RecordStep::Unlink],
        "the marker's write and the local record's removal both failed"
    );
    let local = owner_records(&setup);
    assert_eq!(
        (
            marker_path(&setup, &tests::local_record()).exists(),
            local.local()
        ),
        (false, Ok(tests::local_record()))
    );
    let request = refused.retirement(shard(), tests::holder().volume).unwrap();
    assert!(
        request.admit(&tests::shard_now(&store)).is_ok(),
        "at E = 1 the record admits the request"
    );
    card.fail = None;
    log.borrow_mut().clear();
    let restarted = restart::tests::restart_of(shard(), tests::holder())
        .run(&mut client(&store), &local, &mut card)
        .expect("the restart runs on the volume");
    assert_eq!(
        *log.borrow(),
        ["start", "ready", "host", "report", "preempt", "report"]
    );
    let current = tests::shard_now(&store);
    assert_eq!(
        (current.attempts, restarted.session().epoch().get()),
        (2, 4)
    );
    assert_eq!(
        request.admit(&current),
        Err(crate::failover::retire::Stale::Target),
        "behind the restart's bump the returned request reads stale"
    );
}

/// KEY-PER-ATTACH through the adapter: a fresh run whose local record would carry another key than the volume record
/// admits refuses `Persist(Key)` before any record step or store write request. The assignment's incarnation-2 record
/// and a kept record under epoch 6 stay byte for byte, an absent record stays absent, and the volume record, `E` and
/// the device stay unchanged. After the refusal over an absent record, a run of the same binding under entry 0's key
/// activates on the same store, and a kept epoch-6 record whose pair the volume record holds replays and activates
/// with no enrollment write.
#[test]
fn a_fresh_record_under_another_key_than_entry_0s_refuses_before_any_write() {
    use crate::failover::fresh::tests::{self, Card, Log};
    use crate::failover::fresh::{Check, Refusals};
    use crate::failover::records::{RecordedPair, ShardRecord, VolumeRecord};
    use crate::storage::store::sim::{Counting, MemLog, Requests};
    use crate::storage::store::{Client, Key};
    use crate::storage::store_tests::{client, shard};
    let epoch_6 = LocalRecord::fresh(
        record().binding().clone(),
        crate::failover::identity::Key::decode((6 << 32) | 1).unwrap(),
        || Some([9; 16]),
    )
    .unwrap();
    let volume = tests::volume_record().volume;
    let counting = |store: &crate::storage::store::sim::Shared, requests: &Requests| {
        Client::open(
            Counting {
                store: store.clone(),
                requests: requests.clone(),
            },
            MemLog::default(),
        )
        .unwrap()
    };
    fn run<S: crate::storage::store::Store, L: crate::storage::store::WatermarkLog>(
        setup: &mut Setup,
        store: &mut Client<S, L>,
        adapter_key: crate::failover::identity::Key,
        card: &mut Card,
    ) -> (
        Result<crate::failover::fresh::Activated, crate::failover::fresh::Refused>,
        Vec<RecordStep>,
    ) {
        let mut refused = None;
        let steps = reached(|| {
            refused = Some(tests::fresh_of(shard(), tests::holder()).run(
                store,
                &mut tests::plane(),
                &mut super::authority::FreshRecords {
                    key: adapter_key,
                    ..fresh_records(setup)
                },
                card,
                &mut Refusals::default(),
            ));
        });
        (refused.unwrap(), steps)
    }
    for (name, seed, adapter_key) in [
        (
            "assignment incarnation 2",
            Some(record()),
            record().pair().key,
        ),
        ("absent record", None, record().pair().key),
        (
            "kept epoch 6",
            Some(epoch_6.clone()),
            tests::local_record().pair().key,
        ),
    ] {
        let mut setup = Setup::seeded(seed.as_ref().unwrap_or(&record()));
        let authority = setup.state.join("authority");
        if seed.is_none() {
            fs::remove_file(&authority).unwrap();
        }
        let before = fs::read(&authority).ok();
        let store = tests::store(tests::shard_record(0), tests::volume_record());
        let requests = Requests::default();
        let mut counted = counting(&store, &requests);
        let log = Log::default();
        let (refused, steps) = run(&mut setup, &mut counted, adapter_key, &mut Card::new(&log));
        let refused = refused.unwrap_err();
        assert_eq!(refused.check, Check::Persist(AdmissionError::Key), "{name}");
        assert!(steps.is_empty(), "{name}: {steps:?}");
        assert_eq!(requests.seen().1, 0, "{name}: no store write request");
        assert_eq!(fs::read(&authority).ok(), before, "{name}");
        assert!(log.borrow().is_empty(), "{name}: no device command");
        let mut held = client(&store);
        assert_eq!(
            held.read::<VolumeRecord>(Key::Volume(volume))
                .unwrap()
                .value(),
            &tests::volume_record(),
            "{name}"
        );
        assert_eq!(
            held.read::<ShardRecord>(Key::Shard(shard()))
                .unwrap()
                .value()
                .attempts,
            0,
            "{name}"
        );
        if seed.is_some() {
            continue;
        }
        let mut card = Card::new(&log);
        card.own = None;
        let (activated, _) = run(
            &mut setup,
            &mut counting(&store, &Requests::default()),
            tests::local_record().pair().key,
            &mut card,
        );
        activated.unwrap_or_else(|refused| panic!("{name}: {refused:?}"));
        let written = LocalRecord::decode(&fs::read(&authority).unwrap()).unwrap();
        assert_eq!(written.pair().key, tests::local_record().pair().key);
        let mut held = client(&store);
        assert_eq!(
            held.read::<VolumeRecord>(Key::Volume(volume))
                .unwrap()
                .value()
                .enrolled(tests::holder().host),
            Some(written.pair())
        );
        assert_eq!(
            held.read::<ShardRecord>(Key::Shard(shard()))
                .unwrap()
                .value()
                .attempts,
            1
        );
    }
    let mut setup = Setup::seeded(&epoch_6);
    let authority = setup.state.join("authority");
    let before = fs::read(&authority).unwrap();
    let store = tests::store(
        tests::shard_record(0),
        VolumeRecord {
            pairs: vec![RecordedPair {
                host: tests::holder().host,
                pair: epoch_6.pair(),
                attach: 0,
                limits: None,
            }],
            ..tests::volume_record()
        },
    );
    let log = Log::default();
    let mut card = Card::new(&log);
    card.own = Some(epoch_6.pair());
    let requests = Requests::default();
    let (activated, _) = run(
        &mut setup,
        &mut counting(&store, &requests),
        tests::local_record().pair().key,
        &mut card,
    );
    activated.unwrap();
    assert_eq!(
        fs::read(&authority).unwrap(),
        before,
        "the kept record replays"
    );
    assert_eq!(store.0.borrow().commit_count(&Key::Volume(volume)), 1);
    let pages = usize::from(tests::shard_record(0).pages.get());
    assert_eq!(
        requests.seen().1,
        3 + pages,
        "no enrollment write: the store's write requests are the bump, the Confirm, one a coverage page and the close"
    );
}

#[test]
fn refusal_marker_read_failure_and_wrong_identity_fail_closed_without_overwrite() {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    use crate::failover::restart::LocalSource;
    for fault in ["mode", "torn", "identity"] {
        let setup = Setup::new();
        let path = marker_path(&setup, &record());
        let bytes = if fault == "identity" {
            other_record().encode().unwrap()
        } else {
            record().encode().unwrap()
        };
        private(&path, &bytes);
        if fault == "mode" {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        }
        if fault == "torn" {
            fs::write(&path, [0; 512]).unwrap();
        }
        let before = fs::read(&path).unwrap();
        let mut local = fresh_records(&setup);
        let refusal = local.persist(&holder(), 0, record().pair().key);
        if fault == "identity" {
            assert_eq!(refusal, Err(AdmissionError::Binding));
        } else {
            assert!(
                matches!(refusal, Err(AdmissionError::RecordCodec(_))),
                "{fault}: {refusal:?}"
            );
        }
        assert_eq!(local.local(), Err(Local::Unreadable), "{fault}");
        assert_eq!(
            local.retain_refusal(&record()),
            refusal.map(drop),
            "{fault}"
        );
        assert_eq!(local.local(), Err(Local::Absent), "{fault}");
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!setup.state.join("authority").exists());
    }
}

#[test]
fn refusal_marker_keeps_same_identity_blocked_and_allows_replacement_identity() {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    use crate::failover::identity::{Incarnation, Key};
    use crate::failover::restart::LocalSource;
    let original = record();
    let own = original.pair().key.incarnation();
    for (attachment, incarnation) in [
        ("attach-replacement", Incarnation::new(900).unwrap()),
        ("attach-replacement", own),
        ("attach-1", Incarnation::new(900).unwrap()),
    ] {
        let mut setup = Setup::new();
        {
            let mut local = fresh_records(&setup);
            local.retain_refusal(&original).unwrap();
        }
        let mut binding = original.binding().clone();
        binding.attachment = attachment.to_owned();
        let key = Key::attachment(incarnation);
        if binding == *original.binding() {
            let mut local = super::authority::FreshRecords {
                lock: &mut setup.lock,
                host: &setup.host.host,
                metadata: &Placement,
                binding,
                key,
            };
            assert_eq!(
                local.persist(&holder(), 0, key),
                Err(AdmissionError::Key),
                "the marker of another incarnation is not consulted"
            );
            continue;
        }
        let replacement = {
            let mut local = super::authority::FreshRecords {
                lock: &mut setup.lock,
                host: &setup.host.host,
                metadata: &Placement,
                binding: binding.clone(),
                key,
            };
            assert_eq!(
                local.retain_refusal(&original),
                Err(AdmissionError::Binding)
            );
            let next = local.persist(&holder(), 0, key).unwrap();
            assert_eq!(next.binding(), &binding);
            assert_eq!(next.pair().key, key);
            assert_eq!(local.local().unwrap(), next);
            next
        };
        let successor = fs::read(setup.state.join("authority")).unwrap();
        let mut old = fresh_records(&setup);
        assert_eq!(
            old.persist(&holder(), 0, record().pair().key),
            Err(AdmissionError::Retained)
        );
        assert_eq!(
            old.retain_refusal(&replacement),
            Err(AdmissionError::Binding)
        );
        assert_eq!(fs::read(setup.state.join("authority")).unwrap(), successor);
        assert!(!marker_path(&setup, &replacement).exists());
        assert_eq!(
            LocalRecord::decode(&fs::read(marker_path(&setup, &original)).unwrap()),
            Ok(original.clone())
        );
    }
}

/// A state directory whose local record is `stored`, with the signed assignment and the host key removed, so no
/// refusal of a restart over it rests on a read of either. Where `marked`, the directory also holds the refusal
/// marker that `stored`'s own attachment retained.
fn state_of(stored: &LocalRecord, marked: bool) -> Setup {
    use crate::failover::fresh::LocalRecords;
    let setup = Setup::seeded(stored);
    fs::remove_file(setup.state.join("assignment")).unwrap();
    fs::remove_file(setup.state.join("host.key")).unwrap();
    if marked {
        super::authority::FreshRecords {
            binding: stored.binding().clone(),
            key: stored.pair().key,
            ..fresh_records(&setup)
        }
        .retain_refusal(stored)
        .unwrap();
    }
    setup
}

/// The shard records the cases of a retained refusal's attachment run a restart over, each at `E = 2`: a record the
/// restart completes on, a record whose page cap lies one byte below the empty coverage page, and a record whose
/// named checkpoint lies at the layout's slot count.
fn records_at_e_2() -> [(&'static str, crate::failover::records::ShardRecord); 3] {
    use crate::failover::restart::tests::{
        below_the_empty_page, named_at_the_slot_count, shard_record,
    };
    [
        ("a record the restart completes on", shard_record(2)),
        (
            "a page cap below the empty page",
            crate::failover::records::ShardRecord {
                page_cap: below_the_empty_page(),
                ..shard_record(2)
            },
        ),
        (
            "a checkpoint at the layout's slot count",
            named_at_the_slot_count(),
        ),
    ]
}

/// The result of `run` over `store` and the state directory of `setup`, where `run` returns its result beside the
/// device log it left. The run sent the store no write request and the device no command, and left each entry of
/// the state directory, any refusal marker included, with the bytes it held.
fn quiet<R>(
    row: &str,
    setup: &Setup,
    store: &crate::storage::store::sim::Shared,
    run: impl FnOnce() -> (R, Vec<&'static str>),
) -> R {
    use crate::failover::restart::tests::writes;
    let entries = || -> Vec<_> {
        entry_names(setup)
            .into_iter()
            .map(|name| {
                let path = setup.state.join(&name);
                let bytes = fs::read(&path).unwrap_or_else(|error| {
                    panic!(
                        "{row}: the entry {} cannot be read: {error}",
                        path.display()
                    )
                });
                (bytes, name)
            })
            .collect()
    };
    let (unwritten, standing) = (writes(store), entries());
    let (result, log) = run();
    assert_eq!(writes(store), unwritten, "{row}: no store write request");
    assert!(log.is_empty(), "{row}: no device command: {log:?}");
    assert_eq!(
        entries(),
        standing,
        "{row}: the state directory is unchanged"
    );
    result
}

/// The refusal of the sample holder's restart over `shard`, `volume` and the host-local source `local` of `setup`,
/// under the conditions of [`quiet`].
fn refused_at_the_local_step(
    row: &str,
    setup: &Setup,
    (shard, volume): (
        crate::failover::records::ShardRecord,
        crate::failover::records::VolumeRecord,
    ),
    local: &impl crate::failover::restart::LocalSource,
) -> crate::failover::restart::Refused {
    use crate::failover::restart::tests::{Card, restart, store};
    let store = store(shard, volume);
    quiet(row, setup, &store, || {
        let mut card = Card::new();
        let refused = restart()
            .run(
                &mut crate::storage::store_tests::client(&store),
                local,
                &mut card,
            )
            .unwrap_err();
        (refused, card.log)
    })
}

/// The state directory of [`state_of`] for `stored` and its marker, with the marker cut to half its bytes: a read
/// of that marker refuses `Local::Unreadable`, as the lock's bare read shows.
fn state_with_the_marker_cut_short(row: &str, stored: &LocalRecord) -> Setup {
    use crate::failover::restart::LocalSource;
    let setup = state_of(stored, true);
    let marker = marker_path(&setup, stored);
    let whole = fs::read(&marker).unwrap();
    fs::write(&marker, &whole[..whole.len() / 2]).unwrap();
    assert_eq!(
        setup.lock.local(),
        Err(Local::Unreadable),
        "{row}: premise: the marker cannot be read"
    );
    setup
}

/// At its local-record step, a restart requests the flip of the tenure it read only on a refusal marker that the
/// attachment it runs for retained. The state directory holds the sample attachment's record beside the marker
/// that attachment retained, and the restart reads the directory through its own fresh records, over each record
/// of [`records_at_e_2`]. The records of the retaining attachment refuse `Local::Retained` with the flip of the
/// read tenure and no recovery hint, over a record with either defect as over the one the restart completes on,
/// and so do its records under a key of the same incarnation and another epoch: the records hold the stored record
/// to the key's incarnation and to no epoch. The records of a replaced binding, of another key incarnation and of
/// both refuse `Local::Binding` with neither target. They return that refusal for the same stored record with no
/// marker beside it, and beside a marker cut short, whose read refuses `Local::Unreadable`: the restart returns
/// the mismatch and not that refusal. They return it as well where the attachment they expect retained a refusal
/// of its own, whose marker stands beside the stored record's: the stored record's mismatch decides, and no marker
/// of the expected identity flips. The caller's check decides ahead of the marker as well: the records of the
/// retaining attachment, over a volume record that enrolls no pair for the host, refuse `Local::Unenrolled` with
/// neither target beside a marker that reads whole and beside such a marker cut short. The rows hold the refusal
/// a run returns, and none observes whether a run opens the marker.
#[test]
fn a_restart_flips_only_on_a_refusal_marker_that_the_attachment_it_runs_for_retained() {
    use crate::failover::identity::{Epoch, Incarnation, Key};
    use crate::failover::records::VolumeRecord;
    use crate::failover::restart::Check;
    use crate::failover::restart::tests::volume_record;
    use crate::failover::retire::Target;
    let original = record();
    let replaced = crate::failover::record::Binding {
        attachment: "attach-replacement".into(),
        ..original.binding().clone()
    };
    let (retaining, later) = (
        original.pair().key,
        Key::attachment(Incarnation::new(900).unwrap()),
    );
    let rows = [
        (
            "the retaining attachment",
            original.binding().clone(),
            retaining,
            Local::Retained,
        ),
        (
            "the retaining attachment under a key of another epoch",
            original.binding().clone(),
            Key::new(Epoch::new(6).unwrap(), retaining.incarnation()),
            Local::Retained,
        ),
        (
            "a replaced binding",
            replaced.clone(),
            retaining,
            Local::Binding,
        ),
        (
            "another key incarnation",
            original.binding().clone(),
            later,
            Local::Binding,
        ),
        (
            "a replaced binding under another key incarnation",
            replaced,
            later,
            Local::Binding,
        ),
    ];
    for (over, shard) in records_at_e_2() {
        for (attachment, binding, key, refusal) in &rows {
            let row = format!("{attachment} over {over}");
            let run = |setup: &Setup| {
                let local = super::authority::FreshRecords {
                    binding: binding.clone(),
                    key: *key,
                    ..fresh_records(setup)
                };
                refused_at_the_local_step(&row, setup, (shard, volume_record()), &local)
            };
            let marked = run(&state_of(&original, true));
            let flip = (*refusal == Local::Retained).then(|| Target::of(&shard));
            assert_eq!(
                (&marked.check, marked.flip, marked.recovery),
                (&Check::Local(*refusal), flip, None),
                "{row}"
            );
            if flip.is_none() {
                assert_eq!(
                    run(&state_of(&original, false)),
                    marked,
                    "{row}: the refusal of the same record with no marker"
                );
                assert_eq!(
                    run(&state_with_the_marker_cut_short(&row, &original)),
                    marked,
                    "{row}: the refusal of the same record beside a marker that cannot be read"
                );
                let both = MarkedState {
                    name: attachment,
                    stored: original.clone(),
                    expecting: Some((binding.clone(), *key)),
                    enrolled: true,
                    refusal: *refusal,
                    expected_marked: true,
                }
                .directory();
                assert_eq!(
                    run(&both),
                    marked,
                    "{row}: the refusal of the same record where the attachment the records expect retained a \
                     refusal as well"
                );
            }
        }
        for cut in [false, true] {
            let beside = if cut {
                "a marker cut short"
            } else {
                "a whole marker"
            };
            let row = format!("the retaining attachment, unenrolled, beside {beside}, over {over}");
            let setup = if cut {
                state_with_the_marker_cut_short(&row, &original)
            } else {
                state_of(&original, true)
            };
            let unenrolled = VolumeRecord {
                pairs: Vec::new(),
                ..volume_record()
            };
            let local = super::authority::FreshRecords {
                binding: original.binding().clone(),
                key: retaining,
                ..fresh_records(&setup)
            };
            let refused = refused_at_the_local_step(&row, &setup, (shard, unenrolled), &local);
            assert_eq!(
                (&refused.check, refused.flip, refused.recovery),
                (&Check::Local(Local::Unenrolled), None, None),
                "{row}"
            );
        }
    }
}

/// A restart over the bare owner lock, which expects no attachment of its own, judges its holder's binding and the
/// volume record's enrollment over the stored record ahead of that record's refusal marker. Each state directory
/// holds one record beside the marker that record's attachment retained, and the restart runs over each record of
/// [`records_at_e_2`]. The holder's own enrolled record refuses `Local::Retained` with the flip of the read tenure
/// and no recovery hint. So does a record of another attachment ID on the holder's instance and volume that carries
/// the pair enrolled for the holder's live attach, whose entry binds the holder's instance or none: the holder's
/// check compares no attachment ID, the live attach entry stands in for it, and the refusal that record retained
/// reads as the holder's own. A record bound to another volume or another instance, a record whose pair the volume
/// record does not enroll or enrolls otherwise, and a record whose live attach entry binds another instance each
/// refuse as they refuse with no marker, with neither target, and refuse the same beside a marker cut short, whose
/// read refuses `Local::Unreadable`: the restart returns the mismatch and not that refusal. The rows hold the
/// refusal a run returns, and none observes whether a run opens the marker.
#[test]
fn a_restart_over_the_owner_lock_judges_its_holder_and_its_enrollment_ahead_of_a_retained_refusal_marker()
 {
    use crate::failover::attachments::InstanceId;
    use crate::failover::evidence::Pair;
    use crate::failover::record::Binding;
    use crate::failover::records::{RecordedPair, VolumeRecord};
    use crate::failover::restart::Check;
    use crate::failover::restart::tests::{OTHER_INSTANCE, bound, volume_record};
    use crate::failover::retire::Target;
    let own = record();
    let unenrolled = VolumeRecord {
        pairs: Vec::new(),
        ..volume_record()
    };
    let altered = VolumeRecord {
        pairs: vec![RecordedPair {
            pair: Pair {
                key: crate::storage::gate_fixture::foreign().key,
                ..own.pair()
            },
            ..volume_record().pairs[0]
        }],
        ..volume_record()
    };
    let mut entry_elsewhere = volume_record();
    entry_elsewhere.events[0].instance = Some(InstanceId::new(OTHER_INSTANCE).unwrap());
    let rows = [
        (
            "the holder's own enrolled record",
            own.clone(),
            volume_record(),
            Local::Retained,
        ),
        (
            "a record of another attachment ID on the holder's instance and volume",
            bound(Binding {
                attachment: "attach-other".into(),
                ..own.binding().clone()
            }),
            volume_record(),
            Local::Retained,
        ),
        (
            "a record bound to another volume",
            bound(Binding {
                volume: "vol-0fffffffffffffff0".into(),
                ..own.binding().clone()
            }),
            volume_record(),
            Local::Binding,
        ),
        (
            "a record bound to another instance",
            bound(Binding {
                instance: "i-0fffffffffffffff0".into(),
                ..own.binding().clone()
            }),
            volume_record(),
            Local::Binding,
        ),
        (
            "a record whose pair the volume record does not enroll",
            own.clone(),
            unenrolled,
            Local::Unenrolled,
        ),
        (
            "a record whose pair differs from the enrolled one",
            own.clone(),
            altered,
            Local::Altered,
        ),
        (
            "a record whose live attach entry binds another instance",
            own,
            entry_elsewhere,
            Local::Binding,
        ),
    ];
    for (over, shard) in records_at_e_2() {
        for (stored_as, stored, volume, refusal) in &rows {
            let row = format!("{stored_as} over {over}");
            let run = |setup: &Setup| {
                refused_at_the_local_step(&row, setup, (shard, volume.clone()), &setup.lock)
            };
            let marked = run(&state_of(stored, true));
            let flip = (*refusal == Local::Retained).then(|| Target::of(&shard));
            assert_eq!(
                (&marked.check, marked.flip, marked.recovery),
                (&Check::Local(*refusal), flip, None),
                "{row}"
            );
            if flip.is_none() {
                assert_eq!(
                    run(&state_of(stored, false)),
                    marked,
                    "{row}: the refusal of the same record with no marker"
                );
                assert_eq!(
                    run(&state_with_the_marker_cut_short(&row, stored)),
                    marked,
                    "{row}: the refusal of the same record beside a marker that cannot be read"
                );
            }
        }
    }
}

/// One state directory a sequence reads its host-local record from: `stored` beside the refusal marker that the
/// attachment of `stored` retained. The sequence reads it through the bare owner lock, or through the directory's
/// fresh records under the binding and the key `expecting` holds. `enrolled` says whether the volume record enrolls
/// the pair of the sequence's own record for its host, and `refusal` is what the sequence's local read returns.
/// Where `expected_marked`, the directory also holds a refusal marker of the identity `expecting` holds, which is
/// another than that of `stored`.
struct MarkedState {
    name: &'static str,
    stored: LocalRecord,
    expecting: Option<(
        crate::failover::record::Binding,
        crate::failover::identity::Key,
    )>,
    enrolled: bool,
    refusal: Local,
    expected_marked: bool,
}

impl MarkedState {
    /// The state directory of [`state_of`] for `stored` and its marker. The marker stands and reads whole: the
    /// lock's bare read, which applies no holder, enrollment or expected-identity check to the stored record,
    /// returns `Local::Retained`. Where `expected_marked`, the fresh records of the row retain a refusal for a
    /// record of the identity they expect, with the pair's host ID of `stored`, and that second marker stands and
    /// decodes as that record.
    fn directory(&self) -> Setup {
        use crate::failover::fresh::LocalRecords;
        use crate::failover::restart::LocalSource;
        let setup = state_of(&self.stored, true);
        assert_eq!(
            setup.lock.local(),
            Err(Local::Retained),
            "{}: premise: the marker stands and reads",
            self.name
        );
        if self.expected_marked {
            let mut records = self
                .fresh_records(&setup)
                .expect("a marker of the expected identity is a row of the fresh records");
            let exhid = self.stored.pair().exhid.bytes();
            let expected =
                LocalRecord::fresh(records.binding.clone(), records.key, || Some(exhid)).unwrap();
            records.retain_refusal(&expected).unwrap();
            assert_ne!(
                marker_path(&setup, &expected),
                marker_path(&setup, &self.stored),
                "{}: premise: the expected identity's marker is another file than the stored record's",
                self.name
            );
            assert_eq!(
                LocalRecord::decode(&fs::read(marker_path(&setup, &expected)).unwrap()),
                Ok(expected),
                "{}: premise: the expected identity's marker stands and reads",
                self.name
            );
        }
        setup
    }

    /// The fresh records the sequence reads `setup` through, or `None` where it reads through the bare owner lock.
    fn fresh_records<'a>(&self, setup: &'a Setup) -> Option<super::authority::FreshRecords<'a>> {
        let (binding, key) = self.expecting.clone()?;
        Some(super::authority::FreshRecords {
            binding,
            key,
            ..fresh_records(setup)
        })
    }
}

/// The state directories that the takeover's and the single-reach restart's cases read, for a sequence whose own
/// record is `own`. Each holds one stored record beside the marker that record's attachment retained, and two
/// hold a second marker.
///
/// Four read as a refusal the sequence's attachment retained, `Local::Retained`: `own` under the bare owner lock;
/// `own` under the fresh records of its binding and key, and of its binding and a key of its incarnation under
/// another epoch, since the records hold the stored record to the key's incarnation alone; and under the bare
/// owner lock a record of another attachment ID on the instance and volume of `own` with the pair of `own`, since
/// the holder's check compares no attachment ID and the live attach entry, which binds the holder's instance or
/// none, stands in for it.
///
/// Four refuse `Local::Binding` as the record and the marker of another attachment: under the bare owner lock a
/// record bound to another volume and one bound to another instance, and under the fresh records the record of
/// `own` read for a replaced binding and for another key incarnation under the stored epoch. Two more hold those
/// two rows of the fresh records again, where the identity the records expect retained a refusal of its own beside
/// the stored record's: the mismatch of the stored record still refuses `Local::Binding`.
///
/// Two hold the record and the marker of `own` where the volume record enrolls no pair for the host, under the
/// bare owner lock and under the fresh records of its binding and key, and refuse `Local::Unenrolled`: the
/// caller's enrollment check decides ahead of the marker.
fn marked_states(own: &LocalRecord) -> Vec<MarkedState> {
    use crate::failover::identity::{Epoch, Incarnation, Key};
    use crate::failover::record::Binding;
    let (binding, pair) = (own.binding().clone(), own.pair());
    let replaced = Binding {
        attachment: "attach-replacement".into(),
        ..binding.clone()
    };
    let later = Key::new(pair.key.epoch(), Incarnation::new(900).unwrap());
    let rebound =
        |binding| LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes())).unwrap();
    let lock = |name, stored, enrolled, refusal| MarkedState {
        name,
        stored,
        expecting: None,
        enrolled,
        refusal,
        expected_marked: false,
    };
    let fresh = |name, binding, key, refusal| MarkedState {
        name,
        stored: own.clone(),
        expecting: Some((binding, key)),
        enrolled: true,
        refusal,
        expected_marked: false,
    };
    vec![
        lock(
            "the holder's own enrolled record",
            own.clone(),
            true,
            Local::Retained,
        ),
        lock(
            "a record of another attachment ID on the holder's instance and volume",
            rebound(Binding {
                attachment: "attach-other".into(),
                ..binding.clone()
            }),
            true,
            Local::Retained,
        ),
        lock(
            "a record bound to another volume",
            rebound(Binding {
                volume: "vol-0fffffffffffffff0".into(),
                ..binding.clone()
            }),
            true,
            Local::Binding,
        ),
        lock(
            "a record bound to another instance",
            rebound(Binding {
                instance: "i-0fffffffffffffff0".into(),
                ..binding.clone()
            }),
            true,
            Local::Binding,
        ),
        lock(
            "the holder's own record, where the volume record enrolls no pair for the host",
            own.clone(),
            false,
            Local::Unenrolled,
        ),
        fresh(
            "the fresh records of the retaining attachment",
            binding.clone(),
            pair.key,
            Local::Retained,
        ),
        fresh(
            "the fresh records of the retaining attachment under a key of another epoch",
            binding.clone(),
            Key::new(Epoch::new(6).unwrap(), pair.key.incarnation()),
            Local::Retained,
        ),
        MarkedState {
            enrolled: false,
            ..fresh(
                "the fresh records of the retaining attachment, where the volume record enrolls no pair for the host",
                binding.clone(),
                pair.key,
                Local::Unenrolled,
            )
        },
        fresh(
            "the fresh records of a replaced binding",
            replaced.clone(),
            pair.key,
            Local::Binding,
        ),
        fresh(
            "the fresh records of another key incarnation",
            binding.clone(),
            later,
            Local::Binding,
        ),
        MarkedState {
            expected_marked: true,
            ..fresh(
                "the fresh records of a replaced binding that retained a refusal as well",
                replaced,
                pair.key,
                Local::Binding,
            )
        },
        MarkedState {
            expected_marked: true,
            ..fresh(
                "the fresh records of another key incarnation that retained a refusal as well",
                binding,
                later,
                Local::Binding,
            )
        },
    ]
}

/// The refusal of the named standby's takeover over `store` and the host-local source `local` of `setup`, under
/// the conditions of [`quiet`].
fn takeover_refused(
    row: &str,
    setup: &Setup,
    store: &crate::storage::store::sim::Shared,
    local: &impl crate::failover::restart::LocalSource,
) -> crate::failover::takeover::Refused {
    use crate::failover::takeover::tests::{
        Card, a_holds_c_registered, c_host, c_pair, takeover_of,
    };
    quiet(row, setup, store, || {
        let mut card = Card::new(c_pair(), &a_holds_c_registered());
        let refused = takeover_of(store, c_host())
            .run(
                &mut crate::storage::store_tests::client(store),
                local,
                &mut card,
            )
            .unwrap_err();
        (refused, card.log)
    })
}

/// The takeover's step 2 reads the standby's host-local record as the restart's step 2 does, so the stored
/// record's judgment decides ahead of that record's refusal marker. Over the record the named standby's takeover
/// completes on, each state directory of [`marked_states`] refuses as its row says, with no recovery tenure: a
/// record the judgment passes as `Local::Retained`, for the refusal it retained; the record of another attachment
/// as `Local::Binding`; and the standby's own record, where the volume record enrolls no pair for the host, as
/// `Local::Unenrolled`. The marker beside the record reads whole in every row. Over a record with either defect,
/// a page cap one byte below the empty page or a named checkpoint at the layout's slot count, step 1 refuses the
/// defect for every directory alike, whatever its local read would return. Every store holds the predecessor's
/// fence mark, and its volume record names the owner and the standby alone, so a takeover that passed its local
/// read over the first record would go on to its compare-and-swap. Each run sends the store no write request and
/// the device no command and leaves the state directory as it stood, the marker among its entries. No directory
/// holds a signed assignment or a host key, so no refusal rests on a read of either.
#[test]
fn a_takeover_refuses_the_stored_record_of_another_attachment_whatever_refusal_marker_stands_beside_it()
 {
    use crate::failover::records::{NamedCheckpoint, ShardRecord};
    use crate::failover::restart::tests::{below_the_empty_page, store};
    use crate::failover::takeover::Check;
    use crate::failover::takeover::tests::{
        c_host, c_record, fence_owner, rewrite_volume, shard_record, with_c,
    };
    use crate::storage::page_coverage::{FenceRefused, FencingRefusal};
    let healthy = shard_record();
    let records = [
        ("a record the takeover completes on", healthy, None),
        (
            "a page cap below the empty page",
            ShardRecord {
                page_cap: below_the_empty_page(),
                ..healthy
            },
            Some(Check::Coverage(FenceRefused::Fencing(
                FencingRefusal::PageCap,
            ))),
        ),
        (
            "a checkpoint at the layout's slot count",
            ShardRecord {
                checkpoint: healthy.checkpoint.map(|named| NamedCheckpoint {
                    slot: with_c().layout.slots,
                    ..named
                }),
                ..healthy
            },
            Some(Check::Named),
        ),
    ];
    for (over, shard, defect) in records {
        for state in marked_states(&c_record()) {
            let row = format!("{} over {over}", state.name);
            let setup = state.directory();
            let store = store(shard, with_c());
            fence_owner(&store);
            if !state.enrolled {
                rewrite_volume(&store, |volume| {
                    volume.pairs.retain(|entry| entry.host != c_host());
                });
            }
            let refused = match state.fresh_records(&setup) {
                None => takeover_refused(&row, &setup, &store, &setup.lock),
                Some(local) => takeover_refused(&row, &setup, &store, &local),
            };
            let check = defect.clone().unwrap_or(Check::Local(state.refusal));
            assert_eq!((refused.check, refused.recovery), (check, None), "{row}");
        }
    }
}

/// The refusal of the sample holder's single-reach restart over `store` and the host-local source `local` of
/// `setup`, under the conditions of [`quiet`].
fn single_reach_restart_refused(
    row: &str,
    setup: &Setup,
    store: &crate::storage::store::sim::Shared,
    local: &impl HoldSource,
) -> crate::failover::single_reach::Refused {
    quiet(row, setup, store, || {
        crate::failover::single_reach::tests::restart_refuses(store, local)
    })
}

/// The single-reach restart reads its host-local record through the shared restart's `bound_record`, so the
/// stored record's judgment decides ahead of that record's refusal marker. Over a record it completes on, each
/// state directory of [`marked_states`] refuses as its row says, with the read tenure as the recovery hint of its
/// local-record step: a record the judgment passes as `Local::Retained`, for the refusal it retained; the record
/// of another attachment as `Local::Binding`; and the holder's own record, where the volume record enrolls no pair
/// for the host, as `Local::Unenrolled`. The marker beside the record reads whole in every row. The rows run over
/// that one record: the restart's checks of the named checkpoint and the page cap stand ahead of this read and are
/// held by its own cases, and no row here pairs either defect with a local record that refuses. Each run sends the
/// store no write request and the device no command of `start`, `ready` or `mint`, the calls its scripted device
/// logs, and leaves the state directory as it stood, the marker among its entries. No directory holds a signed
/// assignment or a host key, so no refusal rests on a read of either.
#[test]
fn a_single_reach_restart_refuses_the_stored_record_of_another_attachment_whatever_refusal_marker_stands_beside_it()
 {
    use crate::failover::restart::tests::{shard_record, store, volume_record};
    use crate::failover::retire::Target;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{created, instance, single};
    let shard = single(shard_record(3), instance());
    // The tenure of the planted record, written from its fields: the hint the restart builds is compared with
    // the record and not with the restart's own projection of it.
    let read = Target {
        generation: shard.generation,
        owner: shard.owner,
        attempts: shard.attempts,
    };
    for state in marked_states(&record()) {
        let row = state.name;
        let setup = state.directory();
        let mut volume = volume_record();
        if !state.enrolled {
            volume.pairs.clear();
        }
        let store = created(shard, |shared| store(shared, volume));
        let refused = match state.fresh_records(&setup) {
            None => single_reach_restart_refused(row, &setup, &store, &setup.lock),
            Some(local) => single_reach_restart_refused(row, &setup, &store, &local),
        };
        assert_eq!(
            (refused.check, refused.recovery),
            (SingleReachCheck::Local(state.refusal), Some(read)),
            "{row}"
        );
    }
}

pub(crate) fn prepared() -> AttachAuthority {
    Setup::new().prepare().unwrap()
}

/// The steps a scripted run reached, in order.
fn reached(run: impl FnOnce()) -> Vec<RecordStep> {
    scripted(vec![], run).1
}

/// The durable replacement's steps, which a write of the local record takes.
pub(super) const WRITE: [RecordStep; 7] = [
    RecordStep::Create,
    RecordStep::Write,
    RecordStep::FileSync,
    RecordStep::Link,
    RecordStep::Rename,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];

const EXCLUSIVE: [RecordStep; 5] = [
    RecordStep::Create,
    RecordStep::Write,
    RecordStep::FileSync,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];

fn local(setup: &Setup) -> Result<LocalRecord, RecordError> {
    LocalRecord::decode(&fs::read(setup.state.join("authority")).unwrap())
}

/// The authority file's bytes and its (device, inode) identity.
fn snapshot(setup: &Setup) -> (Vec<u8>, (u64, u64)) {
    let path = setup.state.join("authority");
    let meta = fs::metadata(&path).unwrap();
    (fs::read(&path).unwrap(), (meta.dev(), meta.ino()))
}

/// The record of an earlier attachment `attach-0` of the sample instance and volume, with host ID `[4; 16]`.
fn earlier_record() -> LocalRecord {
    let mut binding = record().binding().clone();
    binding.attachment = "attach-0".into();
    LocalRecord::fresh(binding, record().pair().key, || Some([4; 16])).unwrap()
}

/// A record the fresh path drew for the sample assignment: its binding and key, and a host ID other than the seeded `[9; 16]` and `[4; 16]`.
fn drawn(seen: &LocalRecord) -> bool {
    seen.binding() == record().binding()
        && seen.pair().key == record().pair().key
        && seen.pair().exhid != record().pair().exhid
        && seen.pair().exhid != earlier_record().pair().exhid
}

/// A fresh-path run's result, its record-and-CAS order and its filesystem steps.
type Fresh = (
    Result<(), FreshError<()>>,
    Vec<&'static str>,
    Vec<RecordStep>,
);

impl Setup {
    /// Runs the fresh path at attempt counter `attempt` with a compare-and-swap that succeeds, and returns its result, the order of its record write, logged as `record` at the directory sync, and its compare-and-swap, logged as `cas`, and the filesystem steps it reached.
    fn fresh(&mut self, attempt: u32) -> Fresh {
        self.fresh_under(&assignment(), attempt)
    }

    fn fresh_under(&mut self, assignment: &AuthenticatedAssignment, attempt: u32) -> Fresh {
        let order = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (log, observed) = (std::rc::Rc::clone(&order), std::rc::Rc::clone(&order));
        SCRIPT.set(Some(Script {
            outcomes: vec![],
            reached: vec![],
            observe: Box::new(move |step| {
                if step == RecordStep::DirectorySync {
                    observed.borrow_mut().push("record");
                }
            }),
        }));
        let result = self.lock.prepare_fresh_verified(
            &self.host.host,
            &Placement,
            assignment,
            attempt,
            crate::failover::identity::Key::attachment(assignment.fields().incarnation),
            move || {
                log.borrow_mut().push("cas");
                Ok(())
            },
        );
        let steps = SCRIPT
            .take()
            .unwrap()
            .reached
            .into_iter()
            .map(|x| x.0)
            .collect();
        let order = order.borrow().clone();
        (result, order, steps)
    }
}

#[test]
fn owner_lock_mappings_refuse_a_non_regular_or_oversized_entry() {
    type Plant = fn(&Path);
    let rows: [(&str, Plant); 4] = [
        ("fifo", |path| {
            let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: `name` is a NUL-terminated path that outlives the call.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        }),
        ("symlink", |path| {
            let target = path.with_extension("target");
            fs::write(&target, "format=4\n").unwrap();
            std::os::unix::fs::symlink(&target, path).unwrap();
        }),
        ("directory", |path| fs::create_dir(path).unwrap()),
        ("oversized", |path| {
            let oversized = usize::try_from(super::mappings::MAPPINGS_BYTES).unwrap() + 1;
            fs::write(path, vec![b'#'; oversized]).unwrap();
        }),
    ];
    for (name, plant) in rows {
        let setup = Setup::new();
        let path = setup.state.join("mappings");
        fs::remove_file(&path).unwrap();
        plant(&path);
        assert!(
            matches!(
                setup.lock.mappings(),
                Err(super::mappings::MappingsError::Io(_))
            ),
            "{name}: the reader refuses the entry before any parse"
        );
    }
}

/// A connect's preparation reads the bound local record and reaches no filesystem write step; its pair is the record's.
#[test]
fn connect_preparation_reads_the_record_and_writes_nothing() {
    let mut setup = Setup::new();
    let mut authority = None;
    assert!(reached(|| authority = Some(setup.prepare().unwrap())).is_empty());
    let authority = authority.unwrap();
    assert_eq!(authority.pair(), record().pair());
    assert_eq!(local(&setup), Ok(record()));
}

/// With the shard record's `E` at zero and no usable record of this attachment, absent, torn or bound elsewhere, the fresh path persists a record with a newly drawn host ID, distinct across the three runs, through every durable-replacement step, before its compare-and-swap runs, and a connect then reads that record.
#[test]
fn local_record_written_before_attempt_cas() {
    let mut drawn_ids = Vec::new();
    for start in ["absent", "torn", "earlier"] {
        let mut setup = Setup::earlier();
        let path = setup.state.join("authority");
        match start {
            "absent" => fs::remove_file(&path).unwrap(),
            "torn" => {
                let mut sector = fs::read(&path).unwrap();
                sector[300] = 1;
                fs::write(&path, sector).unwrap();
            }
            _ => {}
        }
        let (result, order, steps) = setup.fresh(0);
        result.unwrap();
        assert_eq!(order, ["record", "cas"], "{start}");
        assert_eq!(steps, WRITE, "{start}");
        let written = local(&setup).unwrap();
        assert!(drawn(&written), "{start}: {written:?}");
        assert!(!drawn_ids.contains(&written.pair().exhid), "{start}");
        drawn_ids.push(written.pair().exhid);
        assert_eq!(setup.prepare().unwrap().into_record(), written, "{start}");
    }
}

#[test]
fn fresh_record_carries_the_assignment_key() {
    let mut setup = Setup::new();
    fs::remove_file(setup.state.join("authority")).unwrap();
    let mut a = sample();
    a.incarnation = crate::failover::identity::Incarnation::new(3).unwrap();
    setup
        .lock
        .prepare_fresh_verified(
            &setup.host.host,
            &Placement,
            &verified(&a),
            0,
            crate::failover::identity::Key::attachment(verified(&a).fields().incarnation),
            || Ok::<(), ()>(()),
        )
        .unwrap();
    let written = local(&setup).unwrap();
    assert_eq!(written.pair().key.encode(), (1u64 << 32) | 3);
    assert_eq!(written.binding(), record().binding());
    assert_ne!(written.pair().exhid, record().pair().exhid);
}

/// A rerun of the fresh path while `E` still reads zero rewrites the record through every durable-replacement step and keeps its host ID, so a rerun handed a stale `E = 0` after an earlier run registered that host ID leaves it in place; once `E > 0` the fresh path refuses `AttemptConsumed` before any filesystem step, the temporary file included, and before its compare-and-swap, leaving the record's bytes and inode as written.
#[test]
fn local_record_rewrite_after_attempt_refused() {
    let mut setup = Setup::earlier();
    setup.fresh(0).0.unwrap();
    let first = local(&setup).unwrap();
    assert!(drawn(&first));
    let before = snapshot(&setup);
    let (result, order, steps) = setup.fresh(0);
    result.unwrap();
    assert_eq!(order, ["record", "cas"]);
    assert_eq!(steps, WRITE);
    assert_eq!(local(&setup), Ok(first));
    assert_ne!(snapshot(&setup).1, before.1, "the rerun replaced the file");
    let rewritten = snapshot(&setup);
    for attempt in [1, 7] {
        let steps = reached(|| {
            assert_eq!(
                setup.lock.prepare_fresh_verified(
                    &setup.host.host,
                    &Placement,
                    &assignment(),
                    attempt,
                    crate::failover::identity::Key::attachment(assignment().fields().incarnation),
                    || -> Result<(), ()> { panic!("compare-and-swap at E > 0") },
                ),
                Err(FreshError::Admission(AdmissionError::AttemptConsumed))
            );
        });
        assert!(steps.is_empty(), "{steps:?}");
    }
    assert_eq!(snapshot(&setup), rewritten);
    assert!(!setup.state.join("authority.tmp").exists());
}

/// A compare-and-swap that fails after the record write returns its own error as `Cas` and leaves the new record written; a later rerun at `E = 0` keeps that host ID, and at `E > 0` the fresh path reaches no filesystem step and no compare-and-swap.
#[test]
fn failed_attempt_cas_returns_its_error_and_leaves_the_record() {
    #[derive(Debug, PartialEq, Eq)]
    struct Unacknowledged;
    let mut setup = Setup::earlier();
    let path = setup.state.join("authority");
    let mut at_cas = None;
    let steps = reached(|| {
        assert_eq!(
            setup.lock.prepare_fresh_verified(
                &setup.host.host,
                &Placement,
                &assignment(),
                0,
                crate::failover::identity::Key::attachment(assignment().fields().incarnation),
                || {
                    at_cas = Some(LocalRecord::decode(&fs::read(&path).unwrap()).unwrap());
                    Err(Unacknowledged)
                }
            ),
            Err(FreshError::Cas(Unacknowledged))
        );
    });
    assert_eq!(steps, WRITE);
    let written = at_cas.unwrap();
    assert!(drawn(&written));
    assert_eq!(local(&setup), Ok(written.clone()));
    setup.fresh(0).0.unwrap();
    assert_eq!(local(&setup), Ok(written));
    let before = snapshot(&setup);
    let steps = reached(|| {
        assert_eq!(
            setup.lock.prepare_fresh_verified(
                &setup.host.host,
                &Placement,
                &assignment(),
                1,
                crate::failover::identity::Key::attachment(assignment().fields().incarnation),
                || -> Result<(), ()> { panic!("compare-and-swap at E > 0") },
            ),
            Err(FreshError::Admission(AdmissionError::AttemptConsumed))
        );
    });
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(snapshot(&setup), before);
    assert!(!setup.state.join("authority.tmp").exists());
}

/// A binding the trusted records do not agree on refuses before connect, with the record unchanged: a record bound to another instance, volume or attachment than the assignment, and a mappings file from another instance or boot.
#[test]
fn ambiguous_binding_refuses() {
    for field in 0..3 {
        let mut setup = Setup::new();
        let mut binding = record().binding().clone();
        match field {
            0 => binding.instance = "i-0fffffffffffffff0".into(),
            1 => binding.volume = "vol-0fffffffffffffff0".into(),
            _ => binding.attachment = "attach-2".into(),
        }
        let other = LocalRecord::fresh(binding, record().pair().key, || Some([9; 16])).unwrap();
        setup.lock.persist_local(&other).unwrap();
        assert_eq!(setup.prepare().unwrap_err(), AdmissionError::Binding);
        assert_eq!(local(&setup), Ok(other));
    }
    for field in 0..2 {
        let mut setup = Setup::new();
        let mut mappings = mappings_tests::sample(None);
        match field {
            0 => mappings.instance = "i-0fffffffffffffff0".into(),
            _ => mappings.boot = "new-boot".into(),
        }
        mappings.write(&setup.state.join("mappings")).unwrap();
        assert_eq!(setup.prepare().unwrap_err(), AdmissionError::Binding);
        assert_eq!(local(&setup), Ok(record()));
    }
    let mut setup = Setup::new();
    fs::remove_file(setup.state.join("authority")).unwrap();
    assert_eq!(setup.prepare().unwrap_err(), AdmissionError::Record);
}

/// Over a recording filesystem, of the fresh path, the connect preparation and a withdrawal, only the fresh path reaches a write step: a connect preparation, a withdrawal of a scripted disk holding the prepared authority (an accepted Register, then quiesce, stop and detach) and a connect preparation after it reach none and leave the record's bytes and inode unchanged; the fresh path at `E = 0` reaches the durable replacement's steps, and at `E > 0` reaches none.
#[test]
fn a_connect_and_a_withdrawal_write_no_local_record_and_the_fresh_path_writes_at_attempt_zero() {
    let mut setup = Setup::new();
    let before = snapshot(&setup);
    let steps = reached(|| {
        let authority = setup.prepare().unwrap();
        crate::storage::device::withdraw_with(authority);
        setup.prepare().unwrap();
    });
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(snapshot(&setup), before);
    let steps = reached(|| {
        setup
            .lock
            .prepare_fresh_verified(
                &setup.host.host,
                &Placement,
                &assignment(),
                0,
                crate::failover::identity::Key::attachment(assignment().fields().incarnation),
                || Ok::<(), ()>(()),
            )
            .unwrap();
    });
    assert_eq!(steps, WRITE);
    let written = snapshot(&setup);
    let steps = reached(|| {
        assert_eq!(
            setup.lock.prepare_fresh_verified(
                &setup.host.host,
                &Placement,
                &assignment(),
                3,
                crate::failover::identity::Key::attachment(assignment().fields().incarnation),
                || Ok::<(), ()>(())
            ),
            Err(FreshError::Admission(AdmissionError::AttemptConsumed))
        );
    });
    assert!(steps.is_empty(), "the fresh path at E > 0 writes nothing");
    assert_eq!(snapshot(&setup), written);
}

/// A failed write step of the fresh path withholds the compare-and-swap and leaves one complete record at every step: the earlier attachment's record until the rename lands, the new record of the sample binding and key after it. A rerun at `E = 0` then leaves a complete record of that binding and key, keeping the host ID of a new record that landed.
#[test]
fn failed_fresh_write_withholds_the_attempt_and_leaves_one_complete_record() {
    for step in [
        RecordStep::Write,
        RecordStep::FileSync,
        RecordStep::Rename,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ] {
        let mut setup = Setup::earlier();
        let path = setup.state.join("authority");
        let observed = path.clone();
        SCRIPT.set(Some(Script {
            outcomes: vec![(step, Scripted::Errno(libc::EIO))],
            reached: vec![],
            observe: Box::new(move |_| {
                let seen = LocalRecord::decode(&fs::read(&observed).unwrap()).unwrap();
                assert!(seen == earlier_record() || drawn(&seen), "{seen:?}");
            }),
        }));
        let mut cas = false;
        assert_eq!(
            setup.lock.prepare_fresh_verified(
                &setup.host.host,
                &Placement,
                &assignment(),
                0,
                crate::failover::identity::Key::attachment(assignment().fields().incarnation),
                || {
                    cas = true;
                    Ok::<(), ()>(())
                }
            ),
            Err(FreshError::Admission(unwritten(
                LocalEntry::Authority,
                failed_at(step),
                libc::EIO
            )))
        );
        assert!(SCRIPT.take().unwrap().outcomes.is_empty());
        assert!(!cas, "{step:?} withheld the compare-and-swap");
        let visible = LocalRecord::decode(&fs::read(&path).unwrap()).unwrap();
        let landed = matches!(step, RecordStep::DirectoryOpen | RecordStep::DirectorySync);
        if landed {
            assert!(drawn(&visible), "{step:?}: {visible:?}");
        } else {
            assert_eq!(visible, earlier_record(), "{step:?}");
        }
        setup.fresh(0).0.unwrap();
        let retried = local(&setup).unwrap();
        assert!(drawn(&retried), "{step:?}: {retried:?}");
        if landed {
            assert_eq!(retried, visible, "{step:?}");
        }
        assert!(!setup.state.join("authority.tmp").exists());
    }
}

/// A stored sector whose crc no longer matches its bytes, here a prefix of another record over the stored record's tail, makes the connect refuse `Torn` before connect and leaves the sector unchanged, for a tear inside each identifier, the host ID and the key, and one at the crc. The fresh path's rename-based replacement leaves a complete old or new record at the path after a failed step, so this case is the damage the crc detects; retiring the volume on the refusal belongs to the restart sequence's caller.
#[test]
fn local_record_torn() {
    let next = other_record().encode().unwrap();
    let mut states = Vec::new();
    for torn in [20, 76, 140, 204, 216, 508] {
        let mut setup = Setup::new();
        let path = setup.state.join("authority");
        let mut sector = fs::read(&path).unwrap();
        sector[..torn].copy_from_slice(&next[..torn]);
        assert!(!states.contains(&sector), "torn at {torn} repeats a state");
        states.push(sector.clone());
        fs::write(&path, &sector).unwrap();
        assert_eq!(
            setup.prepare().unwrap_err(),
            AdmissionError::RecordCodec(RecordError::Torn),
            "torn at {torn}"
        );
        assert_eq!(fs::read(&path).unwrap(), sector);
    }
}

/// A public state directory, a missing host key, an assignment of a legacy length, of the 763-byte format-1 length or missing, and a wrong host key refuse in directory, key, length and tag order before the instance metadata service is contacted, on the connect path and on the fresh path at `E = 0` and `E > 0`, with no filesystem write step, no compare-and-swap and the record and assignment unchanged.
#[test]
fn assignmentless_legacy_keyless_and_public_directories_refuse_before_metadata() {
    use crate::failover::assignment::AssignmentError;
    type Fault<'a> = &'a dyn Fn(&Path);
    let cases: [(Fault<'_>, AdmissionError); 6] = [
        (
            &|state| fs::set_permissions(state, fs::Permissions::from_mode(0o755)).unwrap(),
            AdmissionError::StateDirectory,
        ),
        (
            &|state| fs::remove_file(state.join("host.key")).unwrap(),
            AdmissionError::HostKey,
        ),
        (
            &|state| fs::write(state.join("assignment"), b"legacy").unwrap(),
            AdmissionError::Assignment(AssignmentError::Length),
        ),
        (
            &|state| fs::write(state.join("assignment"), [1; 763]).unwrap(),
            AdmissionError::Assignment(AssignmentError::Length),
        ),
        (
            &|state| fs::remove_file(state.join("assignment")).unwrap(),
            AdmissionError::Assignment(AssignmentError::Length),
        ),
        (
            &|state| fs::write(state.join("host.key"), [0; 32]).unwrap(),
            AdmissionError::Assignment(AssignmentError::Tag),
        ),
    ];
    for (at, (fault, expected)) in cases.iter().enumerate() {
        for fresh in [None, Some(0), Some(1)] {
            let mut setup = Setup::new();
            fault(&setup.state);
            let before = snapshot(&setup);
            let assignment = fs::read(setup.state.join("assignment")).ok();
            let steps = reached(|| {
                let result = match fresh {
                    Some(attempt) => setup.lock.prepare_fresh(
                        &setup.host.host,
                        attempt,
                        record().pair().key,
                        || -> Result<(), ()> { panic!("a refused admission reached the CAS") },
                    ),
                    None => setup
                        .lock
                        .prepare_authority(&setup.host.host, &Unreached)
                        .map(drop)
                        .map_err(FreshError::Admission),
                };
                assert_eq!(
                    result,
                    Err(FreshError::Admission(*expected)),
                    "{at} fresh {fresh:?}"
                );
            });
            assert!(steps.is_empty(), "{at} fresh {fresh:?}: {steps:?}");
            assert_eq!(snapshot(&setup), before, "{at} fresh {fresh:?}");
            assert_eq!(
                fs::read(setup.state.join("assignment")).ok(),
                assignment,
                "{at} fresh {fresh:?}"
            );
        }
    }
}

#[test]
fn authority_files_require_private_regular_bounded_bytes() {
    for name in ["host.key", "assignment", "authority"] {
        for fault in ["mode", "symlink", "length", "directory"] {
            let mut setup = Setup::new();
            let path = setup.state.join(name);
            let bound = fs::read(&path).unwrap().len();
            match fault {
                "mode" => fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap(),
                "symlink" => {
                    let target = setup.state.join("private-target");
                    fs::rename(&path, &target).unwrap();
                    std::os::unix::fs::symlink(target, &path).unwrap();
                }
                "length" => fs::write(&path, vec![0; bound + 1]).unwrap(),
                "directory" => {
                    fs::remove_file(&path).unwrap();
                    fs::create_dir(&path).unwrap();
                }
                _ => unreachable!(),
            }
            let result = if name == "authority" {
                setup.prepare()
            } else {
                setup.lock.prepare_authority(&setup.host.host, &Placement)
            };
            let expected = match name {
                "host.key" => AdmissionError::HostKey,
                "assignment" => {
                    AdmissionError::Assignment(crate::failover::assignment::AssignmentError::Length)
                }
                "authority" => AdmissionError::RecordCodec(RecordError::Length),
                _ => unreachable!(),
            };
            assert_eq!(result.unwrap_err(), expected, "{name} {fault}");
        }
    }
}

/// An `authority` file of the 283-byte format-1 record length refuses `Length` at a connect and stays unchanged.
#[test]
fn a_format_one_length_record_refuses_without_rewrite() {
    let mut setup = Setup::new();
    let path = setup.state.join("authority");
    fs::write(&path, [1; 283]).unwrap();
    let before = snapshot(&setup);
    assert_eq!(
        setup.prepare().unwrap_err(),
        AdmissionError::RecordCodec(RecordError::Length)
    );
    assert_eq!(snapshot(&setup), before);
}

/// Every admission refusal, from the instance metadata, the mappings file or the assignment, refuses on both the connect and the fresh path, at `E = 0` and at `E > 0`, with its own error, no filesystem write step, no compare-and-swap and the record unchanged; an instance mismatch refuses `Instance` before the record read even when the record is absent.
#[test]
fn imds_and_mapping_mismatches_refuse_before_publication() {
    struct Observation {
        instance: &'static str,
        az: &'static str,
    }
    impl Metadata for Observation {
        fn get(&self, path: &str) -> io::Result<String> {
            match path {
                "instance-id" => Ok(self.instance.into()),
                "placement/availability-zone" => Ok(self.az.into()),
                _ => panic!("unexpected metadata path"),
            }
        }
    }
    const OBSERVED: Observation = Observation {
        instance: "i-0123456789abcdef0",
        az: "us-east-1a",
    };
    let unchanged = |_: &mut Mappings| {};
    let eni_only = |m: &mut Mappings| {
        m.nvme = None;
        m.eni = Some(mappings_tests::eni(1));
    };
    let other_instance = |m: &mut Mappings| m.instance = "i-0fffffffffffffff0".into();
    let other_boot = |m: &mut Mappings| m.boot = "new-boot".into();
    type Case<'a> = (
        Observation,
        &'a dyn Fn(&mut Mappings),
        Assignment,
        AdmissionError,
    );
    let mut cases: Vec<Case<'_>> = vec![];
    let zone = super::authority::state_file_cause(AdmissionError::Az);
    assert!(zone.ends_with("or is another zone than the assignment names"));
    for (instance, az, expected) in [
        ("i-other", "us-east-1a", AdmissionError::Instance),
        ("i-0123456789abcdef0", "us-east-1b", AdmissionError::Az),
        ("i-0123456789abcdef0", "", AdmissionError::Az),
        ("i-0123456789abcdef0", "US-EAST-1A", AdmissionError::Az),
    ] {
        cases.push((Observation { instance, az }, &unchanged, sample(), expected));
    }
    cases.push((OBSERVED, &eni_only, sample(), AdmissionError::Volume));
    cases.push((OBSERVED, &other_instance, sample(), AdmissionError::Binding));
    cases.push((OBSERVED, &other_boot, sample(), AdmissionError::Binding));
    let mut other_volume = sample();
    other_volume.volume = "vol-0fffffffffffffff0".into();
    cases.push((OBSERVED, &unchanged, other_volume, AdmissionError::Volume));
    for deletion in [None, Some(true)] {
        let mut a = sample();
        a.delete_on_termination = deletion;
        cases.push((OBSERVED, &unchanged, a, AdmissionError::DeleteOnTermination));
    }
    for (observation, mappings, a, expected) in &cases {
        for path in [None, Some(0), Some(1)] {
            let mut setup = Setup::new();
            let mut written = mappings_tests::sample(None);
            mappings(&mut written);
            if written != mappings_tests::sample(None) {
                written.write(&setup.state.join("mappings")).unwrap();
            }
            let before = snapshot(&setup);
            let steps = reached(|| {
                let result = match path {
                    Some(attempt) => setup.lock.prepare_fresh_verified(
                        &setup.host.host,
                        observation,
                        &verified(a),
                        attempt,
                        crate::failover::identity::Key::attachment(
                            verified(a).fields().incarnation,
                        ),
                        || -> Result<(), ()> { panic!("a refused admission reached the CAS") },
                    ),
                    None => setup
                        .lock
                        .prepare_verified(&setup.host.host, observation, verified(a))
                        .map(drop)
                        .map_err(FreshError::Admission),
                };
                assert_eq!(result, Err(FreshError::Admission(*expected)), "{path:?}");
            });
            assert!(steps.is_empty(), "{expected:?} {path:?}: {steps:?}");
            assert_eq!(snapshot(&setup), before, "{expected:?} {path:?}");
        }
    }
    let setup = Setup::new();
    fs::remove_file(setup.state.join("authority")).unwrap();
    assert_eq!(
        setup
            .lock
            .prepare_verified(
                &setup.host.host,
                &Observation {
                    instance: "i-other",
                    az: "us-east-1a"
                },
                assignment()
            )
            .unwrap_err(),
        AdmissionError::Instance
    );
}

#[test]
fn owner_lock_pins_the_canonical_directory_after_a_link_is_retargeted() {
    let setup = Setup::new();
    let target = setup.state.join("target");
    super::prepare_state_dir(&target, fs::metadata("/proc/self").unwrap().uid()).unwrap();
    mappings_tests::sample(None)
        .write(&target.join("mappings"))
        .unwrap();
    let link = setup.state.join("state-link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let locked = OwnerLock::acquire(&link).unwrap();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&setup.state, &link).unwrap();
    assert_eq!(locked.state_dir(), fs::canonicalize(target).unwrap());
    assert_ne!(locked.state_dir(), setup.lock.state_dir());
    assert_eq!(locked.mappings().unwrap(), setup.lock.mappings().unwrap());
}

#[test]
fn a_link_placed_above_the_locked_directory_is_checked_through_its_target() {
    use std::os::unix::fs::DirBuilderExt;
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let state = fs::canonicalize(&setup.state).unwrap();
    let middle = state.join("middle");
    let locked = middle.join("locked");
    super::prepare_state_dir(&locked, owner).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    let lock = OwnerLock::acquire(&locked).unwrap();
    let private = state.join("private");
    // The fixture sets the mode, so the directory is private under any umask of the test process; a default mode
    // leaves the group's write bit under a umask of 0o002, and the check refuses it. Of the host the case rests on
    // the chain above the state `Setup` makes: each directory that stands from the root down to `.tmp` in the home
    // directory, or in the working directory where `HOME` is unset, is owned by root or this user and writable by
    // neither its group nor others.
    fs::DirBuilder::new().mode(0o700).create(&private).unwrap();
    fs::rename(&middle, private.join("middle")).unwrap();
    std::os::unix::fs::symlink(private.join("middle"), &middle).unwrap();
    assert_eq!(
        super::binder::private_canonical(&locked, owner),
        Ok(fs::canonicalize(&locked).unwrap())
    );
    assert_ne!(fs::canonicalize(&locked).unwrap(), locked);
    assert_eq!(
        lock.prepare_authority(setup.host(), &Placement)
            .unwrap_err(),
        AdmissionError::HostKey
    );
    let shared = state.join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    fs::rename(private.join("middle"), shared.join("middle")).unwrap();
    fs::remove_file(&middle).unwrap();
    std::os::unix::fs::symlink(shared.join("middle"), &middle).unwrap();
    assert_eq!(
        super::private_state_dir(&locked, owner),
        Err(fs::canonicalize(&shared).unwrap())
    );
    for suffix in ["/", "//", "/."] {
        let mut spelled = middle.clone().into_os_string();
        spelled.push(suffix);
        assert_eq!(
            super::private_state_dir(std::path::Path::new(&spelled), owner),
            Err(fs::canonicalize(&shared).unwrap()),
            "{suffix}"
        );
    }
    assert_eq!(
        lock.prepare_authority(setup.host(), &Placement)
            .unwrap_err(),
        AdmissionError::StateDirectory
    );
}

#[test]
fn production_attach_refuses_keyless_and_invalid_config_without_publication() {
    use crate::native::{Environment, registration_tests};
    use crate::storage::{ReservationLimits, SpdkAttachError, SpdkConfig, SpdkDisk};
    let setup = Setup::new();
    fs::remove_file(setup.state.join("host.key")).unwrap();
    let before = fs::read(setup.state.join("authority")).unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = ReservationLimits::new(3, 2, 10, 20).unwrap();
    let config = SpdkConfig {
        queue_depth: 8,
        queue_pairs: 1,
        timeout_io_us: Some(1),
        timeout_admin_us: 1,
        slice: None,
    };
    assert!(matches!(
        SpdkDisk::<crate::storage::device::Spdk>::attach(
            &setup.host.host,
            &setup.lock,
            &Unreached,
            &mut registration,
            config,
            limits
        ),
        Err(SpdkAttachError::Authority(AdmissionError::HostKey))
    ));
    let invalid = SpdkConfig {
        queue_depth: 0,
        ..config
    };
    assert!(matches!(
        SpdkDisk::<crate::storage::device::Spdk>::attach(
            &setup.host.host,
            &setup.lock,
            &Unreached,
            &mut registration,
            invalid,
            limits
        ),
        Err(SpdkAttachError::Config)
    ));
    assert_eq!(fs::read(setup.state.join("authority")).unwrap(), before);
}

/// The host-ID draw passes a successful fill through unchanged, an all-zero fill included, so the record's zero redraw runs, and yields nothing for a failed fill.
#[test]
fn host_id_draw_passes_zero_fills_through() {
    use super::authority::host_id_draw;
    assert_eq!(host_id_draw(|_| Ok(())), Some([0; 16]));
    assert_eq!(
        host_id_draw(|bytes| {
            bytes.fill(3);
            Ok(())
        }),
        Some([3; 16])
    );
    assert_eq!(
        host_id_draw(|_| Err(crate::entropy::EntropyError::Unavailable { code: 38 })),
        None
    );
}

/// An `authority` file that exists and cannot be read as a private regular file of at most one sector, by mode, symlink, size or file type, makes the fresh path refuse `RecordCodec(Length)` with no filesystem write step and no compare-and-swap, leaving the path as it was, so a record the fresh path cannot read keeps whatever host ID it holds.
#[test]
fn fresh_path_refuses_an_unreadable_record_without_writing() {
    for fault in ["mode", "symlink", "length", "directory"] {
        let mut setup = Setup::new();
        let path = setup.state.join("authority");
        let target = setup.state.join("private-target");
        match fault {
            "mode" => fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap(),
            "symlink" => {
                fs::rename(&path, &target).unwrap();
                std::os::unix::fs::symlink(&target, &path).unwrap();
            }
            "length" => fs::write(&path, vec![0; 513]).unwrap(),
            "directory" => {
                fs::remove_file(&path).unwrap();
                fs::create_dir(&path).unwrap();
            }
            _ => unreachable!(),
        }
        let before = fs::symlink_metadata(&path).unwrap();
        let steps = reached(|| {
            assert_eq!(
                setup.lock.prepare_fresh_verified(
                    &setup.host.host,
                    &Placement,
                    &assignment(),
                    0,
                    crate::failover::identity::Key::attachment(assignment().fields().incarnation),
                    || -> Result<(), ()> { panic!("an unreadable record reached the CAS") },
                ),
                Err(FreshError::Admission(AdmissionError::RecordCodec(
                    RecordError::Length
                ))),
                "{fault}"
            );
        });
        assert!(steps.is_empty(), "{fault}: {steps:?}");
        let after = fs::symlink_metadata(&path).unwrap();
        assert_eq!(
            (after.ino(), after.mode(), after.len()),
            (before.ino(), before.mode(), before.len()),
            "{fault}"
        );
        if fault == "symlink" {
            assert_eq!(
                LocalRecord::decode(&fs::read(&target).unwrap()),
                Ok(record())
            );
        }
    }
}

/// A local record of this attachment's binding that holds another key incarnation than the assignment refuses `Key` on the fresh path, with no write step and no compare-and-swap, and at a connect, leaving the record unchanged.
#[test]
fn a_record_with_another_key_refuses_on_both_paths() {
    for key in [
        other_record().pair().key,
        crate::failover::identity::Key::attachment(other_record().pair().key.incarnation()),
    ] {
        let other = LocalRecord::fresh(record().binding().clone(), key, || Some([9; 16])).unwrap();
        let mut setup = Setup::seeded(&other);
        let before = snapshot(&setup);
        let steps = reached(|| {
            assert_eq!(
                setup.lock.prepare_fresh_verified(
                    &setup.host.host,
                    &Placement,
                    &assignment(),
                    0,
                    crate::failover::identity::Key::attachment(assignment().fields().incarnation),
                    || -> Result<(), ()> { panic!("a key conflict reached the CAS") },
                ),
                Err(FreshError::Admission(AdmissionError::Key))
            );
        });
        assert!(steps.is_empty(), "{steps:?}");
        assert_eq!(setup.prepare().unwrap_err(), AdmissionError::Key);
        assert_eq!(snapshot(&setup), before);
    }
}

#[test]
fn a_record_keyed_before_the_fixed_epoch_keeps_its_key() {
    let a = sample();
    let earlier = LocalRecord::fresh(
        record().binding().clone(),
        crate::failover::identity::Key::new(
            crate::failover::identity::Epoch::new(6).unwrap(),
            a.incarnation,
        ),
        || Some([9; 16]),
    )
    .unwrap();
    let bytes = earlier.encode().unwrap();
    assert_eq!(&bytes[212..220], &[2, 0, 0, 0, 6, 0, 0, 0]);
    let mut setup = Setup::seeded(&earlier);
    let before = snapshot(&setup);
    assert_eq!(before.0, bytes);
    let authority = setup.prepare().unwrap();
    assert_eq!(authority.pair().key.encode(), (6u64 << 32) | 2);
    assert_eq!(authority.pair(), earlier.pair());
    assert_eq!(snapshot(&setup), before, "the connect rewrites nothing");
    assert_eq!(
        setup.lock.prepare_fresh_verified(
            &setup.host.host,
            &Placement,
            &assignment(),
            0,
            crate::failover::identity::Key::attachment(a.incarnation),
            || -> Result<(), ()> { panic!("a key refusal runs no compare-and-swap") },
        ),
        Err(FreshError::Admission(AdmissionError::Key)),
        "the kept record's epoch-6 key is not the key the caller admits"
    );
    assert_eq!(snapshot(&setup), before, "the key refusal rewrites nothing");
    setup
        .lock
        .prepare_fresh_verified(
            &setup.host.host,
            &Placement,
            &assignment(),
            0,
            earlier.pair().key,
            || Ok::<(), ()>(()),
        )
        .unwrap();
    assert_eq!(
        local(&setup),
        Ok(earlier),
        "the fresh rerun keeps the stored key and host ID"
    );
}

/// KEY-PER-ATTACH at the assignment-backed preparation: over an absent record, a key other than the one the record
/// would carry refuses `Key` with no record step, no authority file and no compare-and-swap; the same binding then
/// prepares under its own key.
#[test]
fn a_fresh_preparation_under_another_key_refuses_before_any_write() {
    let mut setup = Setup::new();
    let authority = setup.state.join("authority");
    fs::remove_file(&authority).unwrap();
    let mut refused = None;
    let steps = reached(|| {
        refused = Some(setup.lock.prepare_fresh_verified(
            &setup.host.host,
            &Placement,
            &assignment(),
            0,
            crate::failover::records::attachment_key(0).unwrap(),
            || -> Result<(), ()> { panic!("a key refusal runs no compare-and-swap") },
        ));
    });
    assert_eq!(
        refused,
        Some(Err(FreshError::Admission(AdmissionError::Key)))
    );
    assert!(steps.is_empty(), "{steps:?}");
    assert!(!authority.exists());
    setup
        .lock
        .prepare_fresh_verified(
            &setup.host.host,
            &Placement,
            &assignment(),
            0,
            record().pair().key,
            || Ok::<(), ()>(()),
        )
        .unwrap();
    assert_eq!(
        LocalRecord::decode(&fs::read(&authority).unwrap())
            .unwrap()
            .pair()
            .key,
        record().pair().key
    );
}

/// The standby's persist writes the record it returns on every call. It keeps the key and host ID of a valid
/// record of the assignment's binding and key, and draws a record over an absent file, a sector that fails
/// decoding and a record bound to another attachment; a retry keeps the record the first call wrote. A key other
/// than the assignment's, over an absent file, a record of another attachment and an unreadable file included, a
/// record of this binding under another key incarnation or under the requested incarnation and another epoch, a file
/// that cannot be read and a retained refusal refuse before any write, the last over a record the persist would
/// otherwise replace. The retained key of a record of this binding persists when the caller requests it, as for the
/// replay of a pair enrolled under it.
#[test]
fn the_standby_persist_keeps_a_bound_record_and_writes_one_over_any_other() {
    let persist = |setup: &Setup| {
        (setup.lock).persist_standby(&setup.host.host, &Placement, record().pair().key)
    };
    let setup = Setup::new();
    let steps = reached(|| assert_eq!(persist(&setup), Ok(record())));
    assert_eq!(steps, WRITE, "a bound record is written again");
    assert_eq!(local(&setup), Ok(record()));

    let absent = Setup::new();
    fs::remove_file(absent.state.join("authority")).unwrap();
    let torn = Setup::new();
    let path = torn.state.join("authority");
    let mut sector = fs::read(&path).unwrap();
    sector[..76].copy_from_slice(&other_record().encode().unwrap()[..76]);
    fs::write(&path, &sector).unwrap();
    assert_eq!(local(&torn), Err(RecordError::Torn));
    for (case, setup) in [
        ("another attachment", Setup::earlier()),
        ("absent", absent),
        ("torn", torn),
    ] {
        let mut written = None;
        let steps = reached(|| written = Some(persist(&setup).unwrap()));
        assert_eq!(steps, WRITE, "{case}");
        let written = written.unwrap();
        assert!(drawn(&written), "{case}: {written:?}");
        assert_eq!(local(&setup), Ok(written.clone()), "{case}");
        let steps = reached(|| assert_eq!(persist(&setup), Ok(written.clone())));
        assert_eq!(steps, WRITE, "{case}: a retry keeps the record it wrote");
    }

    // KEY-PER-ATTACH: a key other than the assignment's, as for a live attach entry whose number the issuer did not
    // read, refuses before any read of the record or write.
    let setup = Setup::new();
    let before = snapshot(&setup);
    let steps = reached(|| {
        let key = other_record().pair().key;
        assert_eq!(
            (setup.lock).persist_standby(&setup.host.host, &Placement, key),
            Err(AdmissionError::Key)
        );
    });
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(snapshot(&setup), before);

    // Only the assignment check refuses here: over an absent file or a record of another attachment the persist
    // would otherwise draw and write a record. The key is another attach entry's, epoch 1 under another
    // incarnation, so a check of the epoch alone admits it.
    let another_attach = crate::failover::identity::Key::attachment(
        crate::failover::identity::Incarnation::new(sample().incarnation.get() + 1).unwrap(),
    );
    let absent = Setup::new();
    fs::remove_file(absent.state.join("authority")).unwrap();
    let steps = reached(|| {
        assert_eq!(
            (absent.lock).persist_standby(&absent.host.host, &Placement, another_attach),
            Err(AdmissionError::Key)
        );
    });
    assert!(steps.is_empty(), "absent: {steps:?}");
    assert!(!absent.state.join("authority").exists(), "absent");
    let setup = Setup::earlier();
    let before = snapshot(&setup);
    let steps = reached(|| {
        assert_eq!(
            (setup.lock).persist_standby(&setup.host.host, &Placement, another_attach),
            Err(AdmissionError::Key)
        );
    });
    assert!(steps.is_empty(), "another attachment: {steps:?}");
    assert_eq!(snapshot(&setup), before, "another attachment");

    // A record of this binding under the requested incarnation and another epoch is kept by no new enrollment: the
    // volume record would refuse its key, so the persist refuses before any write.
    let epoch_six = LocalRecord::fresh(
        record().binding().clone(),
        crate::failover::identity::Key::new(
            crate::failover::identity::Epoch::new(6).unwrap(),
            sample().incarnation,
        ),
        || Some([9; 16]),
    )
    .unwrap();
    let setup = Setup::seeded(&epoch_six);
    let before = snapshot(&setup);
    let steps = reached(|| assert_eq!(persist(&setup), Err(AdmissionError::Key)));
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(snapshot(&setup), before);
    let steps = reached(|| {
        assert_eq!(
            (setup.lock).persist_standby(&setup.host.host, &Placement, epoch_six.pair().key),
            Ok(epoch_six.clone())
        );
    });
    assert_eq!(
        steps, WRITE,
        "the replay of a pair enrolled under the retained key"
    );
    // A retained key of another epoch replays only the kept record that holds it: over an absent file, a torn
    // sector or a record of another attachment the persist draws nothing under that key.
    let absent = Setup::new();
    fs::remove_file(absent.state.join("authority")).unwrap();
    let torn = Setup::new();
    let path = torn.state.join("authority");
    let mut sector = fs::read(&path).unwrap();
    sector[..76].copy_from_slice(&other_record().encode().unwrap()[..76]);
    fs::write(&path, &sector).unwrap();
    for (case, setup) in [
        ("absent", absent),
        ("torn", torn),
        ("another attachment", Setup::earlier()),
    ] {
        let path = setup.state.join("authority");
        let before = fs::read(&path).ok();
        let steps = reached(|| {
            assert_eq!(
                (setup.lock).persist_standby(&setup.host.host, &Placement, epoch_six.pair().key),
                Err(AdmissionError::Key),
                "{case}"
            );
        });
        assert!(steps.is_empty(), "{case}: {steps:?}");
        assert_eq!(fs::read(&path).ok(), before, "{case}");
    }

    let other = LocalRecord::fresh(
        record().binding().clone(),
        other_record().pair().key,
        || Some([9; 16]),
    )
    .unwrap();
    let setup = Setup::seeded(&other);
    let before = snapshot(&setup);
    let steps = reached(|| assert_eq!(persist(&setup), Err(AdmissionError::Key)));
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(snapshot(&setup), before);

    let setup = Setup::new();
    let path = setup.state.join("authority");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let before = snapshot(&setup);
    let unreadable = AdmissionError::RecordCodec(RecordError::Length);
    let steps = reached(|| assert_eq!(persist(&setup), Err(unreadable)));
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(snapshot(&setup), before);
    let steps = reached(|| {
        assert_eq!(
            (setup.lock).persist_standby(&setup.host.host, &Placement, another_attach),
            Err(AdmissionError::Key),
            "the assignment check runs before the record read"
        );
    });
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(snapshot(&setup), before);

    let setup = Setup::earlier();
    crate::failover::fresh::LocalRecords::retain_refusal(&mut fresh_records(&setup), &record())
        .unwrap();
    let before = snapshot(&setup);
    let steps = reached(|| assert_eq!(persist(&setup), Err(AdmissionError::Retained)));
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(snapshot(&setup), before);
    assert_eq!(local(&setup), Ok(earlier_record()));
}

/// A standby persist whose write fails returns `DurableWrite` at each step. A step before the rename leaves the
/// earlier record at the path; the directory steps after it leave the drawn record there, and the retry writes
/// that record again, through its directory sync, before it returns it, so the host ID of an enrollment is the one
/// a completed durable write holds.
#[test]
fn a_failed_standby_persist_refuses_and_its_retry_rewrites_the_landed_record() {
    for step in [
        RecordStep::Write,
        RecordStep::FileSync,
        RecordStep::Rename,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ] {
        let setup = Setup::earlier();
        let path = setup.state.join("authority");
        SCRIPT.set(Some(Script {
            outcomes: vec![(step, Scripted::Errno(libc::EIO))],
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
        let refused = setup
            .lock
            .persist_standby(&setup.host.host, &Placement, record().pair().key);
        assert!(SCRIPT.take().unwrap().outcomes.is_empty(), "{step:?}");
        assert_eq!(
            refused,
            Err(unwritten(LocalEntry::Authority, failed_at(step), libc::EIO)),
            "{step:?}"
        );
        let visible = LocalRecord::decode(&fs::read(&path).unwrap()).unwrap();
        let landed = matches!(step, RecordStep::DirectoryOpen | RecordStep::DirectorySync);
        if landed {
            assert!(drawn(&visible), "{step:?}: {visible:?}");
        } else {
            assert_eq!(visible, earlier_record(), "{step:?}");
        }
        if landed {
            // The same directory step fails on the retry that keeps the landed record.
            SCRIPT.set(Some(Script {
                outcomes: vec![(step, Scripted::Errno(libc::EIO))],
                reached: vec![],
                observe: Box::new(|_| {}),
            }));
            let refused =
                setup
                    .lock
                    .persist_standby(&setup.host.host, &Placement, record().pair().key);
            assert!(SCRIPT.take().unwrap().outcomes.is_empty(), "{step:?}");
            assert_eq!(
                refused,
                Err(unwritten(LocalEntry::Authority, failed_at(step), libc::EIO)),
                "{step:?}"
            );
            assert_eq!(local(&setup), Ok(visible.clone()), "{step:?}");
        }
        let mut retried = None;
        let steps = reached(|| {
            retried = Some(
                setup
                    .lock
                    .persist_standby(&setup.host.host, &Placement, record().pair().key)
                    .unwrap(),
            );
        });
        assert_eq!(
            steps, WRITE,
            "{step:?}: the retry reaches its directory sync"
        );
        let retried = retried.unwrap();
        assert!(drawn(&retried), "{step:?}: {retried:?}");
        if landed {
            assert_eq!(retried, visible, "{step:?}: the landed host ID is kept");
        }
        assert_eq!(local(&setup), Ok(retried), "{step:?}");
    }
}

fn entry(kind: super::DeviceKind, pci: (u16, u16)) -> super::NvmeBinding {
    super::NvmeBinding {
        kind,
        pci,
        ..mappings_tests::sample(None).nvme.unwrap()
    }
}

fn mapped(nvme: super::NvmeBinding) -> Setup {
    let setup = Setup::new();
    let written = Mappings {
        nvme: Some(nvme),
        ..mappings_tests::sample(None)
    };
    written.write(&setup.state.join("mappings")).unwrap();
    setup
}

const UNATTACHED: [(super::DeviceKind, (u16, u16)); 3] = [
    (super::DeviceKind::Nvme, (0x1d0f, 0xcd02)),
    (super::DeviceKind::Ebs, (0x1d0f, 0xcd01)),
    (super::DeviceKind::Ebs, (0x144d, 0x8061)),
];

const ATTACHED: [(super::DeviceKind, (u16, u16)); 3] = [
    (super::DeviceKind::Nvme, (0x1d0f, 0xcd01)),
    (super::DeviceKind::Hdd, (0x1d0f, 0xcd02)),
    (super::DeviceKind::Hdd, (0x1d0f, 0x8061)),
];

#[test]
fn the_fresh_record_writer_refuses_a_mapped_kind_the_driver_does_not_attach_before_its_write_and_bump()
 {
    for (kind, pci) in UNATTACHED.into_iter().chain(ATTACHED) {
        let mut setup = mapped(entry(kind, pci));
        let before = snapshot(&setup);
        let (result, order, steps) = setup.fresh(0);
        assert_eq!(
            result,
            Err(FreshError::Admission(AdmissionError::Unattached)),
            "{kind} on {pci:04x?}"
        );
        assert_eq!((order, steps), (vec![], vec![]), "{kind} on {pci:04x?}");
        assert_eq!(snapshot(&setup), before, "{kind} on {pci:04x?}");
    }
    for (kind, pci) in ATTACHED {
        let _assumed = crate::storage::device::assume_supplies(kind);
        let mut setup = mapped(entry(kind, pci));
        let (result, order, _) = setup.fresh(0);
        assert_eq!(result, Ok(()), "{kind} on {pci:04x?}");
        assert_eq!(order, ["record", "cas"], "{kind} on {pci:04x?}");
    }
}

#[test]
fn the_standby_persist_refuses_a_mapped_kind_the_driver_does_not_attach_before_its_write() {
    for (kind, pci) in UNATTACHED.into_iter().chain(ATTACHED) {
        let setup = mapped(entry(kind, pci));
        let before = snapshot(&setup);
        let steps = reached(|| {
            assert_eq!(
                (setup.lock).persist_standby(&setup.host.host, &Placement, record().pair().key),
                Err(AdmissionError::Unattached),
                "{kind} on {pci:04x?}"
            );
        });
        assert_eq!(steps, vec![], "{kind} on {pci:04x?}");
        assert_eq!(snapshot(&setup), before, "{kind} on {pci:04x?}");
    }
    for (kind, pci) in ATTACHED {
        let _assumed = crate::storage::device::assume_supplies(kind);
        let setup = mapped(entry(kind, pci));
        let mut persisted = None;
        let steps = reached(|| {
            persisted = Some((setup.lock).persist_standby(
                &setup.host.host,
                &Placement,
                record().pair().key,
            ));
        });
        let persisted = persisted.unwrap();
        assert_eq!(persisted, Ok(record()), "{kind} on {pci:04x?}");
        assert_eq!(steps, WRITE, "{kind} on {pci:04x?}: the durable write");
        assert_eq!(local(&setup), Ok(record()), "{kind} on {pci:04x?}");
    }
}

#[test]
fn the_fresh_records_persist_refuses_a_mapped_kind_the_driver_does_not_attach_before_its_write() {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    for (kind, pci) in UNATTACHED.into_iter().chain(ATTACHED) {
        let setup = mapped(entry(kind, pci));
        let before = snapshot(&setup);
        let steps = reached(|| {
            assert_eq!(
                fresh_records(&setup).persist(&holder(), 0, record().pair().key),
                Err(AdmissionError::Unattached),
                "{kind} on {pci:04x?}"
            );
        });
        assert_eq!(steps, vec![], "{kind} on {pci:04x?}");
        assert_eq!(snapshot(&setup), before, "{kind} on {pci:04x?}");
    }
    for (kind, pci) in ATTACHED {
        let _assumed = crate::storage::device::assume_supplies(kind);
        let setup = mapped(entry(kind, pci));
        let mut persisted = None;
        let steps = reached(|| {
            persisted = Some(fresh_records(&setup).persist(&holder(), 0, record().pair().key));
        });
        let persisted = persisted.unwrap();
        assert_eq!(persisted, Ok(record()), "{kind} on {pci:04x?}");
        assert_eq!(steps, WRITE, "{kind} on {pci:04x?}: the durable write");
        assert_eq!(local(&setup), Ok(record()), "{kind} on {pci:04x?}");
    }
}

#[test]
fn each_writer_refuses_a_mapped_serial_of_another_volume_before_its_write_and_bump() {
    const OTHER: &str = "vol0fedcba9876543210";
    const HDD: (super::DeviceKind, (u16, u16)) = (super::DeviceKind::Hdd, (0x1d0f, 0x8061));
    let with_serial = |kind, pci, serial: &str| {
        mapped(super::NvmeBinding {
            serial: serial.into(),
            ..entry(kind, pci)
        })
    };
    for (kind, pci) in [EBS, HDD] {
        let _assumed =
            (kind != super::DeviceKind::Ebs).then(|| crate::storage::device::assume_supplies(kind));
        let setup = with_serial(kind, pci, OTHER);
        assert_eq!(
            crate::storage::device::recorded_identity(
                setup.lock.mappings().unwrap().nvme.as_ref().unwrap()
            ),
            Err(crate::storage::device::IdentityPart::SerialRule),
            "{kind} on {pci:04x?}: premise: the driver refuses the recorded serial"
        );
        assert_eq!(
            writers_that_admit(|| with_serial(kind, pci, OTHER)),
            Vec::<String>::new(),
            "{kind} on {pci:04x?}"
        );
        let mut control = with_serial(kind, pci, "vol0123456789abcdef0");
        let (result, order, _) = control.fresh(0);
        assert_eq!(
            (result, order),
            (Ok(()), vec!["record", "cas"]),
            "{kind} on {pci:04x?}: the mapping's own serial"
        );
    }
}

fn writers_that_admit(mapped: impl Fn() -> Setup) -> Vec<String> {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    let mut wrong = Vec::new();
    let mut fresh = mapped();
    let before = snapshot(&fresh);
    let (result, order, steps) = fresh.fresh(0);
    if result != Err(FreshError::Admission(AdmissionError::Unattached))
        || (order.clone(), steps.clone()) != (vec![], vec![])
        || snapshot(&fresh) != before
    {
        wrong.push(format!("fresh: {result:?} {order:?} {steps:?}"));
    }
    let standby = mapped();
    let before = snapshot(&standby);
    let mut persisted = None;
    let steps = reached(|| {
        persisted = Some((standby.lock).persist_standby(
            &standby.host.host,
            &Placement,
            record().pair().key,
        ));
    });
    if persisted != Some(Err(AdmissionError::Unattached))
        || !steps.is_empty()
        || snapshot(&standby) != before
    {
        wrong.push(format!("standby: {persisted:?} {steps:?}"));
    }
    let records = mapped();
    let before = snapshot(&records);
    let mut persisted = None;
    let steps = reached(|| {
        persisted = Some(fresh_records(&records).persist(&holder(), 0, record().pair().key));
    });
    if persisted != Some(Err(AdmissionError::Unattached))
        || !steps.is_empty()
        || snapshot(&records) != before
    {
        wrong.push(format!("fresh records: {persisted:?} {steps:?}"));
    }
    wrong
}

const EBS: (super::DeviceKind, (u16, u16)) = (super::DeviceKind::Ebs, (0x1d0f, 0x8061));

#[test]
fn each_writer_refuses_a_mapping_of_namespace_zero_or_the_all_namespaces_id_before_its_write_and_bump()
 {
    let at = |kind, pci, nsid| {
        mapped(super::NvmeBinding {
            nsid,
            ..entry(kind, pci)
        })
    };
    for (kind, pci) in ATTACHED.into_iter().chain([EBS]) {
        let _assumed =
            (kind != super::DeviceKind::Ebs).then(|| crate::storage::device::assume_supplies(kind));
        for nsid in [0, u32::MAX] {
            assert_eq!(
                writers_that_admit(|| at(kind, pci, nsid)),
                Vec::<String>::new(),
                "{kind} on {pci:04x?} at namespace ID {nsid:#x}"
            );
        }
        for nsid in [1, u32::MAX - 1] {
            let mut control = at(kind, pci, nsid);
            let (result, order, _) = control.fresh(0);
            assert_eq!(
                (result, order),
                (Ok(()), vec!["record", "cas"]),
                "{kind} on {pci:04x?}: the same row at namespace ID {nsid:#x} writes"
            );
        }
    }
}

#[test]
fn each_writer_refuses_a_recorded_geometry_no_attach_accepts_before_its_write_and_bump() {
    const HDD: (super::DeviceKind, (u16, u16)) = (super::DeviceKind::Hdd, (0x1d0f, 0x8061));
    let refused = [
        ("a sector size of zero", 0, 64 << 30),
        (
            "a sector size below 512 that divides the unit",
            256,
            64 << 30,
        ),
        ("a sector size above the unit", 8192, 64 << 30),
        (
            "a sector size that does not divide the unit",
            1536,
            1536 << 20,
        ),
        ("a capacity of zero", 512, 0),
        ("a capacity below one unit", 512, 2048),
        ("a capacity of no whole sectors", 512, 4097),
        (
            "a capacity of no whole 4096-byte sectors",
            4096,
            (64 << 30) + 512,
        ),
    ];
    let written = [(512, 4096), (512, 4608), (4096, 4096), (4096, 64 << 30)];
    let with_geometry = |(kind, pci), sector_size, capacity| {
        mapped(super::NvmeBinding {
            sector_size,
            capacity,
            ..entry(kind, pci)
        })
    };
    for row in [EBS, HDD] {
        let (kind, pci) = row;
        let _assumed =
            (kind != super::DeviceKind::Ebs).then(|| crate::storage::device::assume_supplies(kind));
        for (name, sector_size, capacity) in refused {
            assert_eq!(
                writers_that_admit(|| with_geometry(row, sector_size, capacity)),
                Vec::<String>::new(),
                "{kind} on {pci:04x?}: {name}: sector size {sector_size} with capacity {capacity}"
            );
        }
        for (sector_size, capacity) in written {
            let mut control = with_geometry(row, sector_size, capacity);
            let (result, order, _) = control.fresh(0);
            assert_eq!(
                (result, order),
                (Ok(()), vec!["record", "cas"]),
                "{kind} on {pci:04x?}: sector size {sector_size} with capacity {capacity} writes"
            );
        }
    }
}

pub(crate) fn hold_path(setup: &Setup, record: &LocalRecord) -> PathBuf {
    setup.state.join(super::authority::unconfirmed_name(
        record.binding(),
        record.pair().key.incarnation(),
    ))
}

/// A hold's file name stays stable across releases, so a hold an earlier build wrote still refuses. The digest runs
/// under its own tag, so it differs from the refusal marker's, and another key incarnation gives another name.
#[test]
fn the_hold_name_is_stable_and_its_digest_is_its_own() {
    use super::authority::{REFUSAL_PREFIX, UNCONFIRMED_PREFIX, refusal_name, unconfirmed_name};
    let (binding, incarnation) = (
        record().binding().clone(),
        record().pair().key.incarnation(),
    );
    let name = unconfirmed_name(&binding, incarnation);
    assert_eq!(name, HOLD_NAME);
    assert_ne!(
        name.strip_prefix(UNCONFIRMED_PREFIX),
        refusal_name(&binding, incarnation).strip_prefix(REFUSAL_PREFIX)
    );
    let other = crate::failover::fresh::tests::local_record()
        .pair()
        .key
        .incarnation();
    assert_ne!(other, incarnation);
    assert_ne!(unconfirmed_name(&binding, other), name);
    let mut attachment = binding.clone();
    attachment.attachment = "attach-replacement".into();
    assert_ne!(unconfirmed_name(&attachment, incarnation), name);
}

const HOLD_NAME: &str =
    "authority-unconfirmed-a3c52b1bcad781ff6a98ce3763a46b8066bbee75c3a41ccdc6f6bfeb6b1a6941";

/// The hold stands from its write to its release, whatever the entry under its name holds, and both production
/// sources read and release the same file. The local record and the marker's reads stay as they were.
#[test]
fn the_hold_file_stands_whatever_its_bytes_until_a_release_removes_it() {
    use crate::failover::restart::LocalSource;
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let path = hold_path(&setup, &own);
    let authority = fs::read(setup.state.join("authority")).unwrap();
    let mut local = owner_records(&setup);
    assert_eq!(
        (local.held(&own), setup.lock.held(&own)),
        (Ok(false), Ok(false))
    );
    assert_eq!(local.release_hold(&own), Ok(()), "an absent hold releases");
    assert_eq!(setup.lock.release_held(&own), Ok(()));

    local.hold(&own).unwrap();
    assert_eq!(
        LocalRecord::decode(&fs::read(&path).unwrap()),
        Ok(own.clone())
    );
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    local.hold(&own).unwrap();
    assert_eq!(hold_files(&setup), 1, "a second write replaces the file");
    assert_eq!(local.local(), Ok(own.clone()), "the hold is no marker");
    assert_eq!(marker_files(&setup), 0);

    let foreign = other_record().encode().unwrap();
    type Plant = (&'static str, Box<dyn Fn(&Path)>);
    let states: [Plant; 5] = [
        ("its own record", Box::new(|_| {})),
        ("no bytes", Box::new(|path| fs::write(path, b"").unwrap())),
        (
            "bytes that decode to no record",
            Box::new(|path| fs::write(path, [0x5a; 64]).unwrap()),
        ),
        (
            "a record of another binding",
            Box::new(move |path| fs::write(path, foreign.as_slice()).unwrap()),
        ),
        (
            "a link to nothing",
            Box::new(|path| {
                fs::remove_file(path).unwrap();
                std::os::unix::fs::symlink("absent", path).unwrap();
            }),
        ),
    ];
    for (state, plant) in &states {
        local.hold(&own).unwrap();
        plant(&path);
        assert_eq!(
            (local.held(&own), setup.lock.held(&own)),
            (Ok(true), Ok(true)),
            "{state}"
        );
        assert_eq!(setup.lock.release_held(&own), Ok(()), "{state}");
        assert_eq!(hold_files(&setup), 0, "{state}");
        assert_eq!(
            (local.held(&own), setup.lock.held(&own)),
            (Ok(false), Ok(false)),
            "{state}"
        );
    }

    fs::create_dir(&path).unwrap();
    assert_eq!(
        setup.lock.held(&own),
        Ok(true),
        "a directory under the name"
    );
    assert_eq!(
        local.release_hold(&own),
        Err(unwritten(
            LocalEntry::Unconfirmed,
            LocalStep::Removal,
            libc::EISDIR
        ))
    );
    assert_eq!(
        local.held(&own),
        Ok(true),
        "a failed release leaves the hold"
    );
    fs::remove_dir(&path).unwrap();

    assert_eq!(local.hold(&other_record()), Err(AdmissionError::Binding));
    assert_eq!(
        local.release_hold(&other_record()),
        Err(AdmissionError::Binding)
    );
    assert_eq!(hold_files(&setup), 0, "a foreign record writes no hold");
    assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
}

/// Rename publishes the hold during both the initial write and release write-back. A scripted unlink errno fails the
/// step ahead of its call, so the original file keeps its bytes.
#[test]
fn a_failed_hold_write_or_release_leaves_the_local_record_and_the_hold_as_its_step_left_it() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let authority = fs::read(setup.state.join("authority")).unwrap();
    let entries = fs::read_dir(&setup.state).unwrap().count();
    let mut local = owner_records(&setup);
    let failing = |step| {
        SCRIPT.set(Some(Script {
            outcomes: vec![(step, Scripted::Errno(libc::EIO))],
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
    };
    let path = hold_path(&setup, &own);
    let earlier = [0x5a; 64];
    for standing in [false, true] {
        for step in WRITE {
            if standing {
                local.hold(&own).unwrap();
                fs::write(&path, earlier).unwrap();
            }
            failing(step);
            let held = local.hold(&own);
            SCRIPT.take().unwrap();
            assert_eq!(
                held,
                Err(unwritten(
                    LocalEntry::Unconfirmed,
                    failed_at(step),
                    libc::EIO
                )),
                "{step:?}"
            );
            let landed = matches!(step, RecordStep::DirectoryOpen | RecordStep::DirectorySync);
            let entry = fs::symlink_metadata(&path)
                .map(|_| fs::read(&path).unwrap())
                .map_err(|error| error.kind());
            let expected = match (landed, standing) {
                (true, _) => Ok(own.encode().unwrap().to_vec()),
                (false, true) => Ok(earlier.to_vec()),
                (false, false) => Err(std::io::ErrorKind::NotFound),
            };
            assert_eq!(
                entry, expected,
                "{step:?}: a write over a hold that stands ({standing}) leaves the name as its step left it"
            );
            assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
            assert_eq!(
                local.hold(&own),
                Ok(()),
                "{step:?}: the next write passes over what the failed one left"
            );
            assert_eq!(hold_files(&setup), 1, "{step:?}: no staging file stays");
            assert_eq!(setup.lock.release_held(&own), Ok(()), "{step:?}");
        }
    }
    // A hold read as absent is synced before it counts as absent, so an unlink whose directory sync never ran
    // cannot come back behind a tenure that the read let through. A hold that stands needs no sync.
    for step in [RecordStep::DirectoryOpen, RecordStep::DirectorySync] {
        for through_the_lock in [false, true] {
            failing(step);
            let read = match through_the_lock {
                true => setup.lock.held(&own),
                false => local.held(&own),
            };
            SCRIPT.take().unwrap();
            assert_eq!(read, Err(Local::Unreadable), "{step:?}");
            failing(step);
            let released = match through_the_lock {
                true => setup.lock.release_held(&own),
                false => local.release_hold(&own),
            };
            SCRIPT.take().unwrap();
            assert_eq!(
                released,
                Err(unwritten(
                    LocalEntry::Unconfirmed,
                    LocalStep::Removal,
                    libc::EIO
                )),
                "{step:?}: a release of an absent hold fails where its sync fails"
            );
            assert_eq!(hold_files(&setup), 0, "{step:?}: no hold where none stood");
        }
    }
    for through_the_lock in [false, true] {
        let steps = reached(|| {
            let released = match through_the_lock {
                true => setup.lock.release_held(&own),
                false => local.release_hold(&own),
            };
            assert_eq!(released, Ok(()));
        });
        assert_eq!(
            steps,
            [
                RecordStep::Probe,
                RecordStep::DirectoryOpen,
                RecordStep::DirectorySync
            ],
            "a release of an absent hold probes first and runs no unlink"
        );
    }
    let absent = reached(|| assert_eq!(setup.lock.held(&own), Ok(false)));
    assert_eq!(
        absent,
        [
            RecordStep::Probe,
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync
        ],
        "an absent hold is read behind a directory sync"
    );
    local.hold(&own).unwrap();
    let standing = reached(|| assert_eq!(setup.lock.held(&own), Ok(true)));
    assert_eq!(
        standing,
        [RecordStep::Probe],
        "a hold that stands is read by its probe alone"
    );
    assert_eq!(setup.lock.release_held(&own), Ok(()));
    let planted = [0x5a; 64];
    let removal = [
        RecordStep::Unlink,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    let failures = [libc::EIO, libc::ENOENT]
        .into_iter()
        .flat_map(|errno| removal.map(|step| (errno, step)));
    for (errno, step) in failures {
        for through_the_lock in [false, true] {
            let at = format!("{step:?} with errno {errno}");
            local.hold(&own).unwrap();
            fs::write(&path, planted).unwrap();
            SCRIPT.set(Some(Script {
                outcomes: vec![(step, Scripted::Errno(errno))],
                reached: vec![],
                observe: Box::new(|_| {}),
            }));
            let released = match through_the_lock {
                true => setup.lock.release_held(&own),
                false => local.release_hold(&own),
            };
            let script = SCRIPT.take().unwrap();
            assert!(
                script.outcomes.is_empty(),
                "{at}: the scripted fault was consumed: {:?}",
                script.outcomes
            );
            let steps: Vec<_> = script
                .reached
                .into_iter()
                .map(|reached| reached.0)
                .collect();
            assert_eq!(
                released,
                Err(unwritten(
                    LocalEntry::Unconfirmed,
                    LocalStep::Removal,
                    errno
                )),
                "{at}"
            );
            assert_eq!(hold_files(&setup), 1, "{at}: the hold stands");
            let bytes = fs::read(&path).unwrap();
            if step == RecordStep::DirectoryOpen {
                assert_eq!(
                    bytes, planted,
                    "{at}: a failed directory open runs no unlink"
                );
                assert_eq!(
                    steps,
                    [
                        RecordStep::Probe,
                        RecordStep::DirectoryOpen,
                        RecordStep::Probe
                    ],
                    "{at}"
                );
            } else if step == RecordStep::Unlink {
                assert_eq!(
                    bytes, planted,
                    "{at}: the scripted errno leaves the entry, which the second probe finds standing"
                );
                assert_eq!(
                    steps,
                    [
                        RecordStep::Probe,
                        RecordStep::DirectoryOpen,
                        RecordStep::Unlink,
                        RecordStep::Probe
                    ],
                    "{at}"
                );
            } else {
                assert_eq!(
                    LocalRecord::decode(&bytes),
                    Ok(own.clone()),
                    "{at}: the release wrote the hold back with its record"
                );
                assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
                let removed = [
                    RecordStep::Probe,
                    RecordStep::DirectoryOpen,
                    RecordStep::Unlink,
                    RecordStep::DirectorySync,
                    RecordStep::Probe,
                ];
                assert_eq!(
                    steps,
                    [&removed[..], &WRITE[..]].concat(),
                    "{at}: the write-back runs through its own directory sync"
                );
            }
            assert_eq!(local.held(&own), Ok(true), "{at}");
            assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
            let again = reached(|| assert_eq!(setup.lock.release_held(&own), Ok(())));
            assert_eq!(
                again,
                [
                    RecordStep::Probe,
                    RecordStep::DirectoryOpen,
                    RecordStep::Unlink,
                    RecordStep::DirectorySync
                ],
                "{at}: a clean retry removes the hold"
            );
            assert_eq!(local.held(&own), Ok(false), "{at}");
        }
    }
    let gone = [false, true]
        .map(|through_the_lock| (through_the_lock, None))
        .into_iter()
        .chain([(true, Some(libc::EIO))]);
    for (through_the_lock, errno) in gone {
        let at = format!(
            "an entry gone ahead of the unlink, through the lock: {through_the_lock}, unlink errno: {errno:?}"
        );
        local.hold(&own).unwrap();
        fs::write(&path, planted).unwrap();
        let mut gone = Some(path.clone());
        SCRIPT.set(Some(Script {
            outcomes: (errno.into_iter())
                .map(|errno| (RecordStep::Unlink, Scripted::Errno(errno)))
                .collect(),
            reached: vec![],
            observe: Box::new(move |step| {
                if step == RecordStep::Unlink
                    && let Some(gone) = gone.take()
                {
                    fs::remove_file(gone).unwrap();
                }
            }),
        }));
        let released = match through_the_lock {
            true => setup.lock.release_held(&own),
            false => local.release_hold(&own),
        };
        let script = SCRIPT.take().unwrap();
        assert!(
            script.outcomes.is_empty(),
            "{at}: the scripted fault was consumed: {:?}",
            script.outcomes
        );
        let steps: Vec<_> = script
            .reached
            .into_iter()
            .map(|reached| reached.0)
            .collect();
        assert_eq!(
            released,
            Err(unwritten(
                LocalEntry::Unconfirmed,
                LocalStep::Removal,
                errno.unwrap_or(libc::ENOENT)
            )),
            "{at}"
        );
        assert_eq!(hold_files(&setup), 1, "{at}: the hold stands");
        assert_eq!(
            LocalRecord::decode(&fs::read(&path).unwrap()),
            Ok(own.clone()),
            "{at}: the release wrote the hold back with its record"
        );
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600, "{at}");
        let unlinked = [
            RecordStep::Probe,
            RecordStep::DirectoryOpen,
            RecordStep::Unlink,
            RecordStep::Probe,
        ];
        assert_eq!(
            steps,
            [&unlinked[..], &WRITE[..]].concat(),
            "{at}: the unlink fails over a name that holds no entry, the probe reads the name absent, and the write-back runs"
        );
        assert_eq!(local.held(&own), Ok(true), "{at}");
        assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
        assert_eq!(setup.lock.release_held(&own), Ok(()), "{at}");
        assert_eq!(local.held(&own), Ok(false), "{at}");
    }
    // If the staged write-back fails before its rename, the exclusively created hold remains at the hold path; if it
    // fails after the rename, the renamed hold remains there.
    for second in WRITE {
        for through_the_lock in [false, true] {
            let at = format!("{second:?} through the lock: {through_the_lock}");
            local.hold(&own).unwrap();
            // The removal's directory open is the first occurrence of that step and takes the scripted pass.
            let mut outcomes = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
            if second == RecordStep::DirectoryOpen {
                outcomes.push((second, Scripted::Pass));
            }
            outcomes.push((second, Scripted::Errno(libc::EIO)));
            SCRIPT.set(Some(Script {
                outcomes,
                reached: vec![],
                observe: Box::new(|_| {}),
            }));
            let released = match through_the_lock {
                true => setup.lock.release_held(&own),
                false => local.release_hold(&own),
            };
            let script = SCRIPT.take().unwrap();
            let left = script.outcomes;
            assert!(left.is_empty(), "{at}: a fault was left: {left:?}");
            assert_eq!(
                released,
                Err(unwritten(
                    LocalEntry::Unconfirmed,
                    LocalStep::Removal,
                    libc::EIO
                )),
                "{at}"
            );
            let steps: Vec<RecordStep> = script.reached.iter().map(|(step, _)| *step).collect();
            let tail = match second {
                RecordStep::DirectoryOpen | RecordStep::DirectorySync => {
                    vec![second, RecordStep::Create]
                }
                _ => [&[second][..], &EXCLUSIVE[..]].concat(),
            };
            assert!(steps.ends_with(&tail), "{at}: {steps:?} ends with {tail:?}");
            assert_eq!(
                LocalRecord::decode(&fs::read(&path).unwrap()),
                Ok(own.clone()),
                "{at}: the written-back hold reads as its record"
            );
            assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600, "{at}");
            assert_eq!(local.held(&own), Ok(true), "{at}");
            assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
            assert_eq!(setup.lock.release_held(&own), Ok(()), "{at}");
            assert_eq!(local.held(&own), Ok(false), "{at}");
            local.hold(&own).unwrap();
            assert_eq!(setup.lock.release_held(&own), Ok(()), "{at}");
            assert_eq!(
                fs::read_dir(&setup.state).unwrap().count(),
                entries,
                "{at}: no staging file stays"
            );
        }
    }
}

#[test]
fn a_release_whose_write_back_meets_an_entry_at_the_staging_name_creates_the_hold_at_its_own_name()
{
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let path = hold_path(&setup, &own);
    let mut staging = path.clone().into_os_string();
    staging.push(".tmp");
    let staging = PathBuf::from(staging);
    let authority = fs::read(setup.state.join("authority")).unwrap();
    let mut local = owner_records(&setup);
    local.hold(&own).unwrap();
    let planted = [0x5a; 64];
    fs::write(&staging, planted).unwrap();
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
        reached: vec![],
        observe: Box::new(|_| {}),
    }));
    let released = setup.lock.release_held(&own);
    let script = SCRIPT.take().unwrap();
    let left = script.outcomes;
    assert!(left.is_empty(), "a fault was left: {left:?}");
    assert_eq!(
        released,
        Err(unwritten(
            LocalEntry::Unconfirmed,
            LocalStep::Removal,
            libc::EIO
        ))
    );
    let steps: Vec<RecordStep> = script.reached.iter().map(|(step, _)| *step).collect();
    let tail = [&[RecordStep::Link][..], &EXCLUSIVE[..]].concat();
    assert!(steps.ends_with(&tail), "{steps:?} ends with {tail:?}");
    assert_eq!(
        LocalRecord::decode(&fs::read(&path).unwrap()),
        Ok(own.clone()),
        "the exclusive create writes the hold back at its own name"
    );
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    assert_eq!(local.held(&own), Ok(true));
    assert_eq!(
        fs::read(&staging).unwrap(),
        planted,
        "the entry at the staging name keeps its bytes"
    );
    assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
    fs::remove_file(&staging).unwrap();
    assert_eq!(setup.lock.release_held(&own), Ok(()));
    assert_eq!(local.held(&own), Ok(false));
}

#[test]
fn a_release_whose_removal_and_both_write_backs_fail_leaves_no_hold_and_a_later_hold_and_release_succeed()
 {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let path = hold_path(&setup, &own);
    let authority = fs::read(setup.state.join("authority")).unwrap();
    let mut local = owner_records(&setup);
    local.hold(&own).unwrap();
    SCRIPT.set(Some(Script {
        outcomes: vec![
            (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
            (RecordStep::Create, Scripted::Errno(libc::EIO)),
            (RecordStep::Create, Scripted::Errno(libc::EIO)),
        ],
        reached: vec![],
        observe: Box::new(|_| {}),
    }));
    let released = setup.lock.release_held(&own);
    let script = SCRIPT.take().unwrap();
    assert!(
        script.outcomes.is_empty(),
        "a fault was left: {:?}",
        script.outcomes
    );
    assert_eq!(
        released,
        Err(unwritten(
            LocalEntry::Unconfirmed,
            LocalStep::Removal,
            libc::EIO
        ))
    );
    let steps: Vec<RecordStep> = script.reached.iter().map(|(step, _)| *step).collect();
    assert!(
        steps.ends_with(&[
            RecordStep::DirectorySync,
            RecordStep::Probe,
            RecordStep::Create,
            RecordStep::Create
        ]),
        "{steps:?}"
    );
    assert_eq!(
        fs::symlink_metadata(&path)
            .map(drop)
            .map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound)
    );
    assert_eq!(local.held(&own), Ok(false));
    assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
    local.hold(&own).unwrap();
    assert_eq!(local.held(&own), Ok(true));
    assert_eq!(setup.lock.release_held(&own), Ok(()));
    assert_eq!(local.held(&own), Ok(false));
}

#[test]
fn a_release_whose_probe_behind_the_failed_removal_errors_writes_no_standing_hold_over() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let path = hold_path(&setup, &own);
    let authority = fs::read(setup.state.join("authority")).unwrap();
    let mut local = owner_records(&setup);
    for step in [
        RecordStep::Unlink,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ] {
        local.hold(&own).unwrap();
        let planted = [0x5a; 64];
        fs::write(&path, planted).unwrap();
        SCRIPT.set(Some(Script {
            outcomes: vec![
                (step, Scripted::Errno(libc::EIO)),
                (RecordStep::Probe, Scripted::Pass),
                (RecordStep::Probe, Scripted::Errno(libc::EACCES)),
            ],
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
        let released = setup.lock.release_held(&own);
        let script = SCRIPT.take().unwrap();
        assert!(
            script.outcomes.is_empty(),
            "{step:?}: {:?}",
            script.outcomes
        );
        let steps = script.reached;
        let steps: Vec<_> = steps.into_iter().map(|reached| reached.0).collect();
        assert_eq!(
            released,
            Err(unwritten(
                LocalEntry::Unconfirmed,
                LocalStep::Removal,
                libc::EIO
            )),
            "{step:?}"
        );
        let write_back = steps.iter().position(|at| *at == RecordStep::Create);
        let write_back = write_back.map(|at| &steps[at..]);
        let bytes = fs::read(&path).unwrap();
        if step == RecordStep::DirectorySync {
            assert_eq!(
                write_back,
                Some(
                    &[
                        RecordStep::Create,
                        RecordStep::Write,
                        RecordStep::FileSync,
                        RecordStep::DirectoryOpen,
                        RecordStep::DirectorySync
                    ][..]
                ),
                "the write-back creates the hold the unlink removed"
            );
            assert_eq!(LocalRecord::decode(&bytes), Ok(own.clone()));
            assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        } else {
            assert_eq!(
                write_back,
                Some(&[RecordStep::Create][..]),
                "{step:?}: the exclusive create fails at the entry that stands"
            );
            assert_eq!(bytes, planted, "{step:?}: the entry keeps its bytes");
        }
        assert_eq!(local.held(&own), Ok(true), "{step:?}");
        assert_eq!(hold_files(&setup), 1, "{step:?}");
        assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
        assert_eq!(setup.lock.release_held(&own), Ok(()), "{step:?}");
        assert_eq!(local.held(&own), Ok(false), "{step:?}");
    }
}

/// After exclusive creation, the entry at the hold path counts as a standing hold even if `Write`, `FileSync`,
/// `DirectoryOpen`, or `DirectorySync` fails.
#[test]
fn a_write_back_whose_exclusive_create_fails_behind_its_create_leaves_an_entry_that_counts_as_the_hold()
 {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let path = hold_path(&setup, &own);
    let authority = fs::read(setup.state.join("authority")).unwrap();
    let encoded = own.encode().unwrap();
    let mut local = owner_records(&setup);
    let failed = Scripted::Errno(libc::EIO);
    let written = [RecordStep::Write, RecordStep::FileSync];
    let cases = [
        (
            "a failed write",
            vec![(RecordStep::Write, failed)],
            vec![RecordStep::Write],
            0,
        ),
        (
            "a write that stops after seven bytes",
            vec![
                (RecordStep::Write, Scripted::Short(7)),
                (RecordStep::Write, failed),
            ],
            vec![RecordStep::Write, RecordStep::Write],
            7,
        ),
        (
            "a failed file sync",
            vec![(RecordStep::FileSync, failed)],
            written.to_vec(),
            encoded.len(),
        ),
        (
            "a failed open of the directory",
            vec![
                (RecordStep::DirectoryOpen, Scripted::Pass),
                (RecordStep::DirectoryOpen, failed),
            ],
            [&written[..], &[RecordStep::DirectoryOpen]].concat(),
            encoded.len(),
        ),
        (
            "a failed sync of the directory",
            vec![(RecordStep::DirectorySync, failed)],
            [
                &written[..],
                &[RecordStep::DirectoryOpen, RecordStep::DirectorySync],
            ]
            .concat(),
            encoded.len(),
        ),
    ];
    for (case, faults, behind, left) in cases {
        local.hold(&own).unwrap();
        let expected = [&[RecordStep::Create][..], &behind].concat();
        let mut outcomes = vec![
            (RecordStep::DirectorySync, failed),
            (RecordStep::Probe, Scripted::Pass),
            (RecordStep::Probe, Scripted::Errno(libc::EACCES)),
        ];
        outcomes.extend(faults);
        SCRIPT.set(Some(Script {
            outcomes,
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
        let released = setup.lock.release_held(&own);
        let script = SCRIPT.take().unwrap();
        assert!(
            script.outcomes.is_empty(),
            "{case}: a scripted fault was left: {:?}",
            script.outcomes
        );
        let steps: Vec<_> = script
            .reached
            .into_iter()
            .map(|reached| reached.0)
            .collect();
        let create = steps.iter().position(|at| *at == RecordStep::Create);
        assert_eq!(
            create.map(|at| &steps[at..]),
            Some(expected.as_slice()),
            "{case}: the exclusive create ends at its failed step"
        );
        assert_eq!(
            released,
            Err(unwritten(
                LocalEntry::Unconfirmed,
                LocalStep::Removal,
                libc::EIO
            )),
            "{case}"
        );
        assert_eq!(
            fs::read(&path).unwrap(),
            encoded[..left],
            "{case}: the entry the failed create left"
        );
        assert_eq!(
            (local.held(&own), setup.lock.held(&own)),
            (Ok(true), Ok(true)),
            "{case}: the entry counts as the hold"
        );
        assert_eq!(hold_files(&setup), 1, "{case}");
        assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
        let again = reached(|| assert_eq!(setup.lock.release_held(&own), Ok(())));
        assert_eq!(
            again,
            [
                RecordStep::Probe,
                RecordStep::DirectoryOpen,
                RecordStep::Unlink,
                RecordStep::DirectorySync
            ],
            "{case}: a clean retry removes the entry"
        );
        assert_eq!(local.held(&own), Ok(false), "{case}");
        assert_eq!(hold_files(&setup), 0, "{case}");
    }
}

/// Another actor removes the hold's entry between the release's probe and its unlink, so the kernel's unlink answers
/// `ENOENT`. The probe behind the failed unlink finds no entry, so the release writes the hold back with its record
/// and returns `DurableWrite`.
#[test]
fn a_release_that_fails_with_an_absent_entry_behind_its_unlink_writes_the_hold_back() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let path = hold_path(&setup, &own);
    let authority = fs::read(setup.state.join("authority")).unwrap();
    let mut local = owner_records(&setup);
    for through_the_lock in [false, true] {
        local.hold(&own).unwrap();
        fs::write(&path, [0x5a; 64]).unwrap();
        let (gone, mut removed) = (path.clone(), false);
        SCRIPT.set(Some(Script {
            outcomes: vec![],
            reached: vec![],
            observe: Box::new(move |at| {
                if at == RecordStep::Unlink && !removed {
                    fs::remove_file(&gone).unwrap();
                    removed = true;
                }
            }),
        }));
        let released = match through_the_lock {
            true => setup.lock.release_held(&own),
            false => local.release_hold(&own),
        };
        let steps: Vec<_> = SCRIPT.take().unwrap().reached;
        let steps: Vec<_> = steps.into_iter().map(|reached| reached.0).collect();
        let at = format!("through the lock: {through_the_lock}");
        assert_eq!(
            released,
            Err(unwritten(
                LocalEntry::Unconfirmed,
                LocalStep::Removal,
                libc::ENOENT
            )),
            "{at}"
        );
        let removal = [
            RecordStep::Probe,
            RecordStep::DirectoryOpen,
            RecordStep::Unlink,
            RecordStep::Probe,
        ];
        assert_eq!(
            steps,
            [&removal[..], &WRITE[..]].concat(),
            "{at}: the probe behind the unlink finds no entry and the release writes the hold back"
        );
        assert_eq!(
            LocalRecord::decode(&fs::read(&path).unwrap()),
            Ok(own.clone()),
            "{at}: the hold stands with its record"
        );
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600, "{at}");
        assert_eq!(hold_files(&setup), 1, "{at}");
        assert_eq!(
            (local.held(&own), setup.lock.held(&own)),
            (Ok(true), Ok(true)),
            "{at}"
        );
        assert_eq!(fs::read(setup.state.join("authority")).unwrap(), authority);
        assert_eq!(setup.lock.release_held(&own), Ok(()), "{at}");
        assert_eq!(local.held(&own), Ok(false), "{at}");
    }
}

/// A hold of another attachment or key incarnation in the same directory is no hold of this one: the read
/// answers by the exact name, and a release removes its own file alone.
#[test]
fn a_hold_of_another_attachment_is_neither_read_nor_removed() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let other = hold_path(&setup, &other_record());
    assert_ne!(other, hold_path(&setup, &own));
    fs::write(&other, other_record().encode().unwrap()).unwrap();
    let mut local = owner_records(&setup);
    assert_eq!(
        (local.held(&own), setup.lock.held(&own)),
        (Ok(false), Ok(false))
    );
    local.hold(&own).unwrap();
    assert_eq!(local.release_hold(&own), Ok(()));
    local.hold(&own).unwrap();
    assert_eq!(setup.lock.release_held(&own), Ok(()));
    local.hold(&own).unwrap();
    assert_eq!(HoldSource::release_held(&local, &own), Ok(()));
    assert_eq!(
        fs::read(&other).unwrap(),
        other_record().encode().unwrap(),
        "the other attachment's hold keeps its bytes"
    );
    assert_eq!(hold_files(&setup), 1);
}

/// The fresh records as a restart source read and release the hold of their own binding and key incarnation
/// alone: a record of another attachment refuses `Binding` at the read and at the release, and the hold stays.
#[test]
fn the_fresh_records_refuse_a_hold_read_or_release_for_a_record_of_another_binding() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let mut local = owner_records(&setup);
    local.hold(&own).unwrap();
    assert_eq!(local.held(&other_record()), Err(Local::Binding));
    assert_eq!(
        local.release_held(&other_record()),
        Err(AdmissionError::Binding)
    );
    assert_eq!(hold_files(&setup), 1, "no refused release removed the hold");

    let mut replaced = own.binding().clone();
    replaced.attachment = "attach-replacement".into();
    let attachment =
        LocalRecord::fresh(replaced, own.pair().key, || Some(own.pair().exhid.bytes())).unwrap();
    let incarnation = record();
    assert_eq!(incarnation.binding(), own.binding());
    assert_ne!(
        incarnation.pair().key.incarnation(),
        own.pair().key.incarnation()
    );
    let authority = setup.state.join("authority");
    let stored = fs::read(&authority).unwrap();
    for (case, foreign) in [
        ("another attachment", attachment),
        ("another key incarnation", incarnation),
    ] {
        fs::write(&authority, foreign.encode().unwrap()).unwrap();
        let theirs = hold_path(&setup, &foreign);
        fs::write(&theirs, [0x5a; 64]).unwrap();
        assert_eq!(
            setup.lock.held(&foreign),
            Ok(true),
            "{case}: the owner lock's gate admits the stored record, so each refusal is the fresh records' own"
        );
        assert_eq!(local.held(&foreign), Err(Local::Binding), "{case}");
        assert_eq!(
            HoldSource::release_held(&local, &foreign),
            Err(AdmissionError::Binding),
            "{case}: the restart's release"
        );
        assert_eq!(
            local.release_hold(&foreign),
            Err(AdmissionError::Binding),
            "{case}: the fresh sequence's release"
        );
        assert_eq!(
            local.hold(&foreign),
            Err(AdmissionError::Binding),
            "{case}: the fresh sequence's write"
        );
        assert_eq!(
            fs::read(&theirs).unwrap(),
            [0x5a; 64],
            "{case}: the other hold keeps its bytes"
        );
        assert_eq!(setup.lock.release_held(&foreign), Ok(()), "{case}");
        assert_eq!(
            hold_files(&setup),
            1,
            "{case}: the fresh records' hold stays"
        );
    }
    fs::write(&authority, stored).unwrap();
    assert_eq!(local.release_held(&own), Ok(()));
    assert_eq!(hold_files(&setup), 0);
}

/// A restart over the owner lock whose read of an absent hold cannot sync the directory ends `Local(Unreadable)`
/// before its connect, over a record that names a checkpoint and over one that names nothing.
#[test]
fn a_restart_over_the_owner_lock_refuses_unreadable_where_the_hold_s_read_cannot_sync() {
    use crate::failover::records::{NamedCheckpoint, ShardRecord};
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Script as Device, fresh_for, fresh_store, instance, restart_for, single,
    };
    use crate::storage::store::Key;
    use crate::storage::store_tests::{client, shard};
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let store = fresh_store(single(
        crate::failover::fresh::tests::shard_record(0),
        instance(),
    ));
    fresh_for(instance())
        .run(
            &mut client(&store),
            &mut owner_records(&setup),
            &mut Device::new(own.pair()),
        )
        .map(drop)
        .expect("the fresh sequence enrolls the pair and releases its hold");
    for named in [false, true] {
        if named {
            let mut other = client(&store);
            let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let held = *read.value();
            let checkpoint = NamedCheckpoint {
                slot: 1,
                session: crate::net::ownership::session_of(held.generation.get() as u32, 2),
                capture: 1,
                units: 2,
            };
            let next = ShardRecord {
                checkpoint: Some(checkpoint),
                cut: 5,
                ..held
            };
            other.replace(&read, next).unwrap();
        }
        let mut script = Device::new(own.pair());
        SCRIPT.set(Some(Script {
            outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
        let refused = restart_for(crate::failover::fresh::tests::holder(), instance())
            .run(&mut client(&store), &setup.lock, &mut script)
            .map(drop);
        SCRIPT.take().unwrap();
        assert_eq!(
            refused.map_err(|refused| refused.check),
            Err(SingleReachCheck::Local(Local::Unreadable)),
            "a record that names a checkpoint: {named}"
        );
        assert!(script.calls().is_empty(), "no device call");
        assert_eq!(
            crate::failover::fresh::tests::shard_now(&store).attempts,
            1,
            "no bump"
        );
    }
}

/// If `DirectoryOpen`, `Unlink` or `DirectorySync` returns `EIO` or `ENOENT` during the release, the restart stops
/// at `Release`.
#[test]
fn a_restart_whose_release_fails_at_the_directory_open_the_unlink_or_the_directory_sync_ends_release_with_the_hold_standing()
 {
    use crate::failover::records::{NamedCheckpoint, ShardRecord};
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Script as Device, fresh_for, fresh_store, instance, restart_for, single,
    };
    use crate::storage::store::Key;
    use crate::storage::store_tests::{client, shard};
    let shard_now = crate::failover::fresh::tests::shard_now;
    let own = crate::failover::fresh::tests::local_record();
    let removal = [
        RecordStep::DirectoryOpen,
        RecordStep::Unlink,
        RecordStep::DirectorySync,
    ];
    let cases = [libc::EIO, libc::ENOENT].into_iter().flat_map(|errno| {
        let staged = removal.iter().enumerate();
        staged.map(move |(stage, step)| (errno, stage, *step))
    });
    for (errno, stage, step) in cases {
        for raced in [false, true] {
            let setup = owner_setup();
            let store = fresh_store(single(
                crate::failover::fresh::tests::shard_record(0),
                instance(),
            ));
            fresh_for(instance())
                .run(
                    &mut client(&store),
                    &mut owner_records(&setup),
                    &mut Device::new(own.pair()),
                )
                .map(drop)
                .expect("the fresh sequence enrolls the pair");
            owner_records(&setup).hold(&own).unwrap();
            let restart = restart_for(crate::failover::fresh::tests::holder(), instance());
            let mut script = Device::new(own.pair());
            SCRIPT.set(Some(Script {
                outcomes: vec![(step, Scripted::Errno(errno))],
                reached: vec![],
                observe: Box::new(|_| {}),
            }));
            let refused = restart
                .run(&mut client(&store), &setup.lock, &mut script)
                .map(drop);
            let script_left = SCRIPT.take().unwrap();
            assert!(
                script_left.outcomes.is_empty(),
                "{step:?} with errno {errno}: the scripted fault was consumed: {:?}",
                script_left.outcomes
            );
            let reached = script_left.reached.into_iter().map(|reached| reached.0);
            let reached: Vec<_> = reached.filter(|at| *at != RecordStep::Probe).collect();
            let step = format!("{step:?} with errno {errno}");
            assert_eq!(
                refused.map_err(|refused| refused.check),
                Err(SingleReachCheck::Release(unwritten(
                    LocalEntry::Unconfirmed,
                    LocalStep::Removal,
                    errno
                ))),
                "{step}"
            );
            let expected = match stage {
                2 => [&removal[..], &WRITE[..]].concat(),
                _ => removal[..=stage].to_vec(),
            };
            assert_eq!(
                reached, expected,
                "{step}: the removal ends at its scripted fault, and a write-back follows the failed sync alone"
            );
            assert_eq!(shard_now(&store).attempts, 2, "behind its own bump");
            assert!(!script.calls().contains(&"mint"), "{:?}", script.calls());
            assert_eq!(
                LocalRecord::decode(&fs::read(hold_path(&setup, &own)).unwrap()),
                Ok(own.clone()),
                "{step}: the hold stands behind the failed release"
            );
            if raced {
                let mut other = client(&store);
                let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                let held = *read.value();
                let checkpoint = NamedCheckpoint {
                    slot: 1,
                    session: crate::net::ownership::session_of(held.generation.get() as u32, 4),
                    capture: 1,
                    units: 2,
                };
                let next = ShardRecord {
                    checkpoint: Some(checkpoint),
                    cut: 5,
                    ..held
                };
                other.replace(&read, next).unwrap();
            }
            let mut script = Device::new(own.pair());
            let next = restart
                .run(&mut client(&store), &setup.lock, &mut script)
                .map(drop);
            if raced {
                assert_eq!(
                    next.map_err(|refused| refused.check),
                    Err(SingleReachCheck::Unconfirmed),
                    "{step}"
                );
                assert!(script.calls().is_empty(), "no device call");
                assert_eq!(shard_now(&store).attempts, 2, "no bump");
                assert_eq!(hold_files(&setup), 1);
            } else {
                assert_eq!(next.map_err(|refused| refused.check), Ok(()), "{step}");
                assert_eq!(shard_now(&store).attempts, 3);
                assert_eq!(hold_files(&setup), 0, "{step}: the retry removed the hold");
            }
        }
    }
}

/// The owner lock answers a hold read or release only for the binding and key incarnation of the stored local
/// record. With holds of attachments A and B at one key incarnation, a restart admitted under A whose stored
/// record changes to B refuses `Binding` at the read and at the release, and B's hold keeps its bytes.
#[test]
fn the_owner_lock_gates_the_hold_s_read_and_release_by_the_stored_local_record() {
    use crate::failover::records::{NamedCheckpoint, ShardRecord};
    use crate::failover::restart::LocalSource;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Script as Device, fresh_for, fresh_store, instance, restart_for, single,
    };
    use crate::storage::store::Key;
    use crate::storage::store_tests::{client, shard};
    struct Admitted<'a>(&'a OwnerLock, LocalRecord, std::cell::Cell<u32>);
    impl LocalSource for Admitted<'_> {
        fn local(&self) -> Result<LocalRecord, Local> {
            self.2.set(self.2.get() + 1);
            Ok(self.1.clone())
        }
    }
    impl HoldSource for Admitted<'_> {
        fn held(&self, record: &LocalRecord) -> Result<bool, Local> {
            self.0.held(record)
        }
        fn release_held(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
            self.0.release_held(record)
        }
    }
    let shard_now = crate::failover::fresh::tests::shard_now;
    let own = crate::failover::fresh::tests::local_record();
    let mut replaced = own.binding().clone();
    replaced.attachment = "attach-replacement".into();
    let other =
        LocalRecord::fresh(replaced, own.pair().key, || Some(own.pair().exhid.bytes())).unwrap();
    assert_eq!(other.pair().key.incarnation(), own.pair().key.incarnation());
    for (switch_at_the_connect, named) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        let setup = owner_setup();
        let store = fresh_store(single(
            crate::failover::fresh::tests::shard_record(0),
            instance(),
        ));
        fresh_for(instance())
            .run(
                &mut client(&store),
                &mut owner_records(&setup),
                &mut Device::new(own.pair()),
            )
            .map(drop)
            .expect("the fresh sequence enrolls the pair");
        owner_records(&setup).hold(&own).unwrap();
        let theirs = hold_path(&setup, &other);
        assert_ne!(theirs, hold_path(&setup, &own));
        fs::write(&theirs, [0x5a; 64]).unwrap();
        assert_eq!(setup.lock.held(&other), Err(Local::Binding));
        assert_eq!(
            setup.lock.release_held(&other),
            Err(AdmissionError::Binding),
            "the stored record is A's, so a release for B is refused before its unlink"
        );
        assert_eq!(setup.lock.held(&own), Ok(true));
        if named {
            let mut racer = client(&store);
            let read = racer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let held = *read.value();
            let checkpoint = NamedCheckpoint {
                slot: 1,
                session: crate::net::ownership::session_of(held.generation.get() as u32, 2),
                capture: 1,
                units: 2,
            };
            let next = ShardRecord {
                checkpoint: Some(checkpoint),
                cut: 5,
                ..held
            };
            racer.replace(&read, next).unwrap();
        }

        let authority = setup.state.join("authority");
        let stored = other.encode().unwrap();
        let switch = move || fs::write(&authority, stored).unwrap();
        let mut script = Device::new(own.pair());
        if switch_at_the_connect {
            script = script.on("start", switch);
        } else {
            switch();
        }
        let admitted = Admitted(&setup.lock, own.clone(), std::cell::Cell::new(0));
        let refused = restart_for(crate::failover::fresh::tests::holder(), instance())
            .run(&mut client(&store), &admitted, &mut script)
            .map(drop);
        assert_eq!(
            admitted.2.get(),
            1,
            "the restart reads the local record once"
        );
        let (check, attempts) = match (switch_at_the_connect, named) {
            (false, _) => (SingleReachCheck::Local(Local::Binding), 1),
            (true, false) => (SingleReachCheck::Release(AdmissionError::Binding), 2),
            (true, true) => (SingleReachCheck::Unconfirmed, 1),
        };
        assert_eq!(
            refused.map_err(|refused| refused.check),
            Err(check),
            "named: {named}"
        );
        assert_eq!(shard_now(&store).attempts, attempts);
        assert_eq!(
            script.calls().is_empty(),
            !switch_at_the_connect || named,
            "a changed identity at the read, and a name under A's standing hold, refuse before any device call"
        );
        assert!(!script.calls().contains(&"mint"), "{:?}", script.calls());
        if switch_at_the_connect && named {
            assert_eq!(setup.lock.held(&own), Ok(true), "the stored record is A's");
            assert_eq!(hold_files(&setup), 2);
            continue;
        }
        assert_eq!(setup.lock.held(&own), Err(Local::Binding));
        assert_eq!(
            setup.lock.release_held(&own),
            Err(AdmissionError::Binding),
            "the stored record is B's, so a release for A is refused"
        );
        let mut fresh = owner_records(&setup);
        assert_eq!(fresh.held(&own), Err(Local::Binding));
        assert_eq!(
            HoldSource::release_held(&fresh, &own),
            Err(AdmissionError::Binding),
            "the fresh records are A's and the stored record is B's"
        );
        assert_eq!(fresh.release_hold(&own), Err(AdmissionError::Binding));
        assert_eq!(hold_files(&setup), 2, "neither hold was removed");
        assert_eq!(fs::read(&theirs).unwrap(), [0x5a; 64]);
        assert_eq!(
            LocalRecord::decode(&fs::read(hold_path(&setup, &own)).unwrap()),
            Ok(own.clone())
        );
    }
}

/// Each answer of the owner lock's gate, by the stored local record it reads.
#[test]
fn the_owner_lock_s_gate_answers_by_the_stored_local_record_s_state() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    owner_records(&setup).hold(&own).unwrap();
    let same_binding = record();
    assert_eq!(same_binding.binding(), own.binding());
    assert_ne!(
        same_binding.pair().key.incarnation(),
        own.pair().key.incarnation()
    );
    fs::write(hold_path(&setup, &same_binding), [0x5a; 64]).unwrap();
    assert_eq!(
        setup.lock.held(&same_binding),
        Err(Local::Binding),
        "another key incarnation alone"
    );
    assert_eq!(
        setup.lock.release_held(&same_binding),
        Err(AdmissionError::Binding)
    );
    let authority = setup.state.join("authority");
    let stored = fs::read(&authority).unwrap();
    fs::write(&authority, [0x5a; 64]).unwrap();
    assert_eq!(setup.lock.held(&own), Err(Local::Unreadable));
    assert!(matches!(
        setup.lock.release_held(&own),
        Err(AdmissionError::RecordCodec(_))
    ));
    fs::remove_file(&authority).unwrap();
    assert_eq!(setup.lock.held(&own), Err(Local::Absent));
    assert_eq!(setup.lock.release_held(&own), Err(AdmissionError::Record));
    assert_eq!(hold_files(&setup), 2, "no refused release removed a hold");
    private(&authority, &stored);
    assert_eq!(setup.lock.held(&own), Ok(true));
    assert_eq!(setup.lock.release_held(&own), Ok(()));
    assert_eq!(hold_files(&setup), 1);
}

/// `EACCES` leaves the hold's presence unknown: the read returns `Local::Unreadable`, and release preserves the hold
/// state and returns `AdmissionError::DurableWrite`.
#[test]
fn a_hold_probe_that_fails_refuses_the_read_and_the_release_and_leaves_the_entry() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let mut local = owner_records(&setup);
    let denied = || {
        SCRIPT.set(Some(Script {
            outcomes: vec![(RecordStep::Probe, Scripted::Errno(libc::EACCES))],
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
    };
    let steps = || {
        let reached = SCRIPT.take().unwrap().reached;
        reached.into_iter().map(|at| at.0).collect::<Vec<_>>()
    };
    for stands in [false, true] {
        if stands {
            local.hold(&own).unwrap();
        }
        for through_the_lock in [false, true] {
            let case = format!("stands: {stands}, through the lock: {through_the_lock}");
            denied();
            let read = match through_the_lock {
                true => setup.lock.held(&own),
                false => local.held(&own),
            };
            assert_eq!(
                steps(),
                [RecordStep::Probe],
                "{case}: the read ends at its probe"
            );
            assert_eq!(read, Err(Local::Unreadable), "{case}");
            denied();
            let released = match through_the_lock {
                true => setup.lock.release_held(&own),
                false => local.release_hold(&own),
            };
            assert_eq!(
                steps(),
                [RecordStep::Probe],
                "{case}: the release ends at its probe, with no unlink and no write-back"
            );
            assert_eq!(
                released,
                Err(unwritten(
                    LocalEntry::Unconfirmed,
                    LocalStep::Removal,
                    libc::EACCES
                )),
                "{case}"
            );
            assert_eq!(hold_files(&setup), usize::from(stands), "{case}");
            assert_eq!(setup.lock.held(&own), Ok(stands), "{case}");
        }
    }
    assert_eq!(setup.lock.release_held(&own), Ok(()));
}

/// A state directory that fails its check reads no hold: each source refuses `Unreadable`, and the single-reach
/// restart over it ends `Local(Unreadable)` before any device call.
#[test]
fn an_unreadable_state_directory_refuses_the_hold_s_read_as_unreadable() {
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Script, fresh_store, instance, restart_for, single,
    };
    use crate::storage::store_tests::client;
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let mut local = owner_records(&setup);
    local.hold(&own).unwrap();
    fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o750)).unwrap();
    let held = (local.held(&own), setup.lock.held(&own));
    let released = (local.release_hold(&own), setup.lock.release_held(&own));
    let rewritten = local.hold(&own);
    let store = fresh_store(single(
        crate::failover::fresh::tests::shard_record(1),
        instance(),
    ));
    let mut script = Script::new(own.pair());
    let refused = restart_for(crate::failover::fresh::tests::holder(), instance())
        .run(&mut client(&store), &setup.lock, &mut script)
        .map(drop);
    fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(held, (Err(Local::Unreadable), Err(Local::Unreadable)));
    assert_eq!(
        released,
        (
            Err(AdmissionError::StateDirectory),
            Err(AdmissionError::StateDirectory)
        )
    );
    assert_eq!(rewritten, Err(AdmissionError::StateDirectory));
    assert_eq!(
        refused.map_err(|refused| refused.check),
        Err(SingleReachCheck::Local(Local::Unreadable))
    );
    assert!(script.calls().is_empty());
    assert_eq!(local.held(&own), Ok(true), "the hold stays");
}

/// A reservation fresh start and the restart behind it, over the production records of a shared-reach attachment:
/// no hold file stands at any record step or at the end, and the store requests, the device commands and the
/// state directory's record steps are the ones this case pins.
#[test]
fn a_reservation_fresh_start_and_restart_write_no_hold_file_and_keep_their_requests_commands_and_record_steps()
 {
    use crate::failover::fresh::Refusals;
    use crate::failover::fresh::tests::{self, Card, Log};
    use crate::storage::store::sim::{MemLog, Recorder, Request};
    use crate::storage::store::{Client, Key};
    use crate::storage::store_tests::shard;
    let setup = owner_setup();
    let store = tests::store(tests::shard_record(0), tests::volume_record());
    let log = Log::default();
    let mut card = Card::new(&log);
    let recorder = Recorder::new(&store);
    let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let keys = |recorder: &Recorder| {
        (recorder.take().into_iter())
            .map(|request| match request {
                Request::Read(key) => (false, key),
                Request::Write(key, _) => (true, key),
                Request::Device(_) => unreachable!("the card traces its own commands"),
            })
            .collect::<Vec<_>>()
    };
    let state = setup.state.clone();
    let held_at_a_step = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = std::rc::Rc::clone(&held_at_a_step);
    SCRIPT.set(Some(Script {
        outcomes: vec![],
        reached: vec![],
        observe: Box::new(move |_| {
            let holds = holds_in(&state);
            seen.set(seen.get() + holds);
        }),
    }));
    let mut local = owner_records(&setup);
    let activated = tests::fresh_of(shard(), tests::holder()).run(
        &mut client,
        &mut tests::plane(),
        &mut local,
        &mut card,
        &mut Refusals::default(),
    );
    assert!(activated.is_ok(), "the fresh start activates");
    let fresh = (keys(&recorder), log.borrow().clone());
    let restarted = crate::failover::restart::tests::restart_of(shard(), tests::holder())
        .run(&mut client, &local, &mut card)
        .map(drop)
        .map_err(|refused| refused.check);
    let restart = (keys(&recorder), log.borrow()[fresh.1.len()..].to_vec());
    let steps: Vec<RecordStep> = (SCRIPT.take().unwrap().reached.into_iter())
        .map(|reached| reached.0)
        .collect();
    assert_eq!(hold_files(&setup), 0, "no hold file at the end");
    assert_eq!(held_at_a_step.get(), 0, "no hold file at any record step");
    assert_eq!(marker_files(&setup), 0);
    let (volume, pages) = (
        Key::Volume(tests::holder().volume),
        [0, 1].map(|page| Key::Page(shard(), page)),
    );
    let shard = Key::Shard(shard());
    let fence = [
        (false, pages[0]),
        (false, pages[1]),
        (true, pages[0]),
        (true, pages[1]),
    ];
    assert_eq!(
        fresh,
        (
            [
                vec![
                    (false, volume),
                    (false, shard),
                    (true, volume),
                    (true, shard),
                    (true, shard)
                ],
                fence.to_vec(),
                vec![(true, shard)]
            ]
            .concat(),
            vec![
                "host", "register", "acquire", "report", "look", "write", "read"
            ]
        ),
        "the fresh start's store requests and device commands"
    );
    assert_eq!(
        restarted,
        Ok(()),
        "the restart reaches the fencing boundary"
    );
    assert_eq!(
        restart,
        (
            [
                vec![
                    (false, volume),
                    (false, shard),
                    (false, volume),
                    (true, shard),
                    (false, volume)
                ],
                fence.to_vec(),
                vec![(true, shard)]
            ]
            .concat(),
            vec!["start", "ready", "host", "report", "preempt", "report"]
        ),
        "the restart's store requests and device commands"
    );
    assert_eq!(
        steps, WRITE,
        "the local record's write, and no step of the restart"
    );
}

const REMOVAL: [RecordStep; 3] = [
    RecordStep::Unlink,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];

fn scripted_leaving<T>(
    outcomes: Vec<(RecordStep, Scripted)>,
    run: impl FnOnce() -> T,
) -> (T, Vec<RecordStep>, Vec<(RecordStep, Scripted)>) {
    SCRIPT.set(Some(Script {
        outcomes,
        reached: vec![],
        observe: Box::new(|_| {}),
    }));
    let result = run();
    let script = SCRIPT.take().unwrap();
    (
        result,
        script.reached.into_iter().map(|x| x.0).collect(),
        script.outcomes,
    )
}

/// `run` must consume every scripted outcome.
fn scripted<T>(
    outcomes: Vec<(RecordStep, Scripted)>,
    run: impl FnOnce() -> T,
) -> (T, Vec<RecordStep>) {
    let (result, reached, untaken) = scripted_leaving(outcomes, run);
    assert!(untaken.is_empty(), "every scripted outcome is taken");
    (result, reached)
}

/// Matching by device and inode keeps the sync `EIO` tied to `directory` across renames.
fn sync_failure_of(directory: &Path) -> Scripted {
    let meta = fs::metadata(directory).unwrap();
    Scripted::ErrnoOn {
        errno: libc::EIO,
        device: meta.dev(),
        inode: meta.ino(),
    }
}

/// State directory mode 0750 triggers refusal cleanup by failing the directory check.
fn refused_check(
    setup: &Setup,
    outcomes: Vec<(RecordStep, Scripted)>,
) -> (Result<(), AdmissionError>, Vec<RecordStep>) {
    use crate::failover::fresh::LocalRecords;
    fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o750)).unwrap();
    let retained = scripted(outcomes, || fresh_records(setup).retain_refusal(&record()));
    fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o700)).unwrap();
    retained
}

/// `CleanupRun` holds the `symlink_metadata` status of `locked_record` ahead of the cleanup, the `retain_refusal`
/// result, the record steps reached and the count of scripted outcomes left untaken.
type CleanupRun = (
    Result<(), io::ErrorKind>,
    Result<(), AdmissionError>,
    Vec<RecordStep>,
    usize,
);

fn cleanup_run(
    setup: &Setup,
    locked_record: &Path,
    plant: Option<&[u8]>,
    outcomes: Vec<(RecordStep, Scripted)>,
) -> CleanupRun {
    use crate::failover::fresh::LocalRecords;
    let stands = || {
        fs::symlink_metadata(locked_record)
            .map(drop)
            .map_err(|error| error.kind())
    };
    if let Some(bytes) = plant
        && stands() == Err(io::ErrorKind::NotFound)
    {
        private(locked_record, bytes);
    }
    let stood = stands();
    let (refused, reached, untaken) =
        scripted_leaving(outcomes, || fresh_records(setup).retain_refusal(&record()));
    (stood, refused, reached, untaken.len())
}

fn removed_then_failed_at_the_locked_sync() -> [CleanupRun; 3] {
    [
        (
            Ok(()),
            Err(AdmissionError::StateDirectory),
            REMOVAL.to_vec(),
            0,
        ),
        (
            Ok(()),
            Err(unwritten(
                LocalEntry::Authority,
                LocalStep::Removal,
                libc::EIO,
            )),
            REMOVAL.to_vec(),
            0,
        ),
        (
            Err(io::ErrorKind::NotFound),
            Err(unwritten(
                LocalEntry::Authority,
                LocalStep::Removal,
                libc::EIO,
            )),
            REMOVAL.to_vec(),
            0,
        ),
    ]
}

/// Refusal cleanup removes the `authority` record of the directory the owner lock holds, syncs that directory, and
/// preserves the record of a stand-in at the state path.
#[test]
fn a_cleanup_behind_a_re_pointed_state_path_removes_the_locked_directory_s_record_alone() {
    const ROWS: [(&str, bool, u32); 3] = [
        ("a link to a stand-in", true, 0o700),
        ("a stand-in directory", false, 0o700),
        ("a stand-in directory of mode 0755", false, 0o755),
    ];
    let marker =
        super::authority::refusal_name(record().binding(), record().pair().key.incarnation());
    let mut outcomes = vec![];
    for (row, link, mode) in ROWS {
        let setup = Setup::new();
        let stored = fs::read(setup.state.join("authority")).unwrap();
        let stand_in = StandIn::new(&setup, link);
        private(
            &stand_in.stand_in.join("authority"),
            b"the stand-in's record",
        );
        fs::set_permissions(&stand_in.stand_in, fs::Permissions::from_mode(mode)).unwrap();
        let (on_stand_in, on_locked) = (
            sync_failure_of(&stand_in.stand_in),
            sync_failure_of(&setup.state),
        );
        stand_in.re_point();

        let locked_record = stand_in.aside.join("authority");
        let retained = [
            (on_stand_in, None),
            (on_locked, Some(&stored[..])),
            (on_locked, None),
        ]
        .map(|(failure, plant)| {
            let outcomes = vec![(RecordStep::DirectorySync, failure)];
            cleanup_run(&setup, &locked_record, plant, outcomes)
        });

        let planted = (
            stand_in.names(),
            fs::read(setup.state.join("authority")).ok(),
        );
        let locked = ["authority", marker.as_str()].map(|name| {
            fs::symlink_metadata(stand_in.aside.join(name))
                .err()
                .map(|error| error.kind())
        });
        stand_in.restore();
        outcomes.push((row, retained, planted, locked));
    }
    assert_eq!(
        outcomes,
        ROWS.map(|(row, ..)| (
            row,
            removed_then_failed_at_the_locked_sync(),
            (
                vec!["authority".to_owned()],
                Some(b"the stand-in's record".to_vec())
            ),
            [Some(io::ErrorKind::NotFound); 2]
        )),
        "(the row, (the locked directory's record ahead of the run, the retention, the record steps reached, the \
         outcomes untaken) with a sync failure scripted on the stand-in, then on the locked directory with the \
         record planted again, then on the locked directory with no record, the stand-in's names and record, the \
         locked directory's record and marker)"
    );
}

/// The owner lock identifies the cleanup target after a rename leaves the state path absent or a regular file
/// occupies the path. Cleanup removes the record from the locked directory, syncs that directory, and preserves any
/// replacement file's bytes; a lock taken afresh on the directory reads no local record.
#[test]
fn a_cleanup_behind_an_absent_or_file_state_path_removes_the_locked_directory_s_record() {
    use crate::failover::restart::LocalSource;
    const FILE: &[u8] = b"a file at the state path";
    let mut outcomes = vec![];
    for file in [false, true] {
        let mut setup = Setup::new();
        let stored = fs::read(setup.state.join("authority")).unwrap();
        let on_locked = sync_failure_of(&setup.state);
        let moved = Aside::of(&setup);
        if file {
            private(&setup.state, FILE);
        }

        let locked_record = moved.aside.join("authority");
        let retained = [
            (vec![], None),
            (
                vec![(RecordStep::DirectorySync, on_locked)],
                Some(&stored[..]),
            ),
            (vec![(RecordStep::DirectorySync, on_locked)], None),
        ]
        .map(|(outcomes, plant)| cleanup_run(&setup, &locked_record, plant, outcomes));

        let locked = fs::symlink_metadata(&locked_record)
            .err()
            .map(|error| error.kind());
        let planted = fs::read(&setup.state).map_err(|error| error.kind());
        drop(moved);
        setup.relock();
        outcomes.push((file, retained, locked, planted, setup.lock.local()));
    }
    assert_eq!(
        outcomes,
        [false, true].map(|file| (
            file,
            removed_then_failed_at_the_locked_sync(),
            Some(io::ErrorKind::NotFound),
            if file {
                Ok(FILE.to_vec())
            } else {
                Err(io::ErrorKind::NotFound)
            },
            Err(Local::Absent)
        )),
        "(a file at the state path, (the locked directory's record ahead of the run, the retention, the record \
         steps reached, the outcomes untaken) with no failure, then with a sync failure scripted on the locked \
         directory and the record planted again, then with that failure and no record, the locked directory's \
         record, the read of the state path, a fresh lock's read of the local record)"
    );
}

#[test]
fn a_cleanup_whose_unlink_fails_refuses_with_durable_write_and_keeps_the_local_record() {
    use std::os::unix::fs::DirBuilderExt;
    let setup = Setup::new();
    let stored = fs::read(setup.state.join("authority")).unwrap();
    let refused = refused_check(
        &setup,
        vec![(RecordStep::Unlink, Scripted::Errno(libc::EIO))],
    );
    let kept = fs::read(setup.state.join("authority")).ok();

    let held = Setup::new();
    let entry = held.state.join("authority");
    fs::remove_file(&entry).unwrap();
    fs::create_dir(&entry).unwrap();
    let planted = fs::symlink_metadata(&entry).unwrap();
    let moved = Aside::of(&held);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&held.state)
        .unwrap();
    private(&held.state.join("authority"), b"the stand-in's record");
    let locked_entry = moved.aside.join("authority");
    let failed = cleanup_run(&held, &locked_entry, None, vec![]);
    let removable = (
        names_in(&held.state),
        fs::read(held.state.join("authority")).ok(),
    );
    let standing = fs::symlink_metadata(&locked_entry)
        .ok()
        .map(|meta| meta.is_dir() && (meta.dev(), meta.ino()) == (planted.dev(), planted.ino()));
    drop(moved);

    assert_eq!(
        ((refused, kept), (failed, removable, standing)),
        (
            (
                (
                    Err(unwritten(
                        LocalEntry::Authority,
                        LocalStep::Removal,
                        libc::EIO
                    )),
                    vec![RecordStep::Unlink]
                ),
                Some(stored)
            ),
            (
                (
                    Ok(()),
                    Err(unwritten(
                        LocalEntry::Authority,
                        LocalStep::Removal,
                        libc::EISDIR
                    )),
                    vec![RecordStep::Unlink],
                    0
                ),
                (
                    vec!["authority".to_owned()],
                    Some(b"the stand-in's record".to_vec())
                ),
                Some(true)
            )
        ),
        "(((the retention, the record steps reached), the local record) with a scripted unlink failure, ((the \
         locked directory's entry ahead of the run, the retention, the record steps reached, the outcomes \
         untaken), the stand-in's names and record, the planted directory standing at the locked directory's \
         `authority`) behind a stand-in whose `authority` an unlink removes)"
    );
}

/// The directory check judges the type, owner and mode of the directory the lock holds. The held directory is
/// moved aside and given a mode that admits its group, and a private stand-in takes its path; an act ahead of
/// the check's walk of the path puts the held directory back there. The check refuses the held directory by its
/// own mode, whatever the path named at an earlier reading. A private held directory at its path is admitted.
#[test]
fn the_directory_check_judges_the_mode_of_the_directory_the_lock_holds() {
    use std::os::unix::fs::DirBuilderExt;
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    assert_eq!(
        setup.lock.check_authority_directory(),
        Ok(owner),
        "the control: a private held directory at its path"
    );
    let aside = setup.state.with_extension("aside");
    let stand_in = setup.state.with_extension("stand-in");
    fs::rename(&setup.state, &aside).unwrap();
    fs::set_permissions(&aside, fs::Permissions::from_mode(0o770)).unwrap();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&setup.state)
        .unwrap();
    let (state, held, away) = (setup.state.clone(), aside.clone(), stand_in.clone());
    let ahead = super::replay_control::ahead_of("directoryWalk", move || {
        fs::rename(&state, &away).unwrap();
        fs::rename(&held, &state).unwrap();
    });

    let checked = setup.lock.check_authority_directory();

    drop(ahead);
    if aside.exists() {
        fs::remove_dir(&setup.state).unwrap();
        fs::rename(&aside, &setup.state).unwrap();
    } else {
        fs::remove_dir(&stand_in).unwrap();
    }
    fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(checked, Err(AdmissionError::StateDirectory));
}

thread_local! {
    /// The descriptor number of the held directory and the answer [`held_reads`] gives for it.
    static HELD_TYPE: std::cell::Cell<Option<(i32, Result<super::local_fs::Magic, i32>)>> =
        const { std::cell::Cell::new(None) };
}

fn held_reads(file: std::os::fd::BorrowedFd<'_>) -> std::io::Result<super::local_fs::Magic> {
    use std::os::fd::AsRawFd;
    match HELD_TYPE.get() {
        Some((held, answer)) if held == file.as_raw_fd() => {
            answer.map_err(std::io::Error::from_raw_os_error)
        }
        _ => super::local_fs::type_of(file),
    }
}

/// [`held_reads`] substitutes `FUSE_SUPER_MAGIC` or `EIO` only for the lock's directory descriptor, and each
/// path-component descriptor gets its file system type from `local_fs::type_of`. `check_authority_directory`
/// returns `Err(AdmissionError::StateDirectory)` for either substitution.
#[test]
fn the_directory_check_refuses_a_held_directory_whose_own_descriptor_reads_a_served_or_unread_type()
{
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let held = setup
        .lock
        .directory()
        .anchored()
        .file_name()
        .and_then(|number| number.to_str()?.parse::<i32>().ok())
        .expect("premise: the held directory's descriptor number");
    let checked = |answer: Option<Result<super::local_fs::Magic, i32>>| {
        HELD_TYPE.set(answer.map(|answer| (held, answer)));
        let reader = StandInType::set(held_reads);
        let checked = (
            super::authority_directory(&setup.state),
            setup.lock.check_authority_directory(),
        );
        drop(reader);
        HELD_TYPE.set(None);
        checked
    };
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        [
            checked(None),
            checked(Some(Ok(libc::FUSE_SUPER_MAGIC))),
            checked(Some(Err(libc::EIO)))
        ],
        [
            (Ok(owner), Ok(owner)),
            (Ok(owner), refused),
            (Ok(owner), refused)
        ],
        "(the path's rule, the held directory's check) with the held descriptor read as its own type, as FUSE, \
         and as a failed read"
    );
}

/// The cleanup must remove the `authority` record of a held directory that reads as FUSE or fails its type read.
#[test]
fn a_retention_behind_a_held_directory_of_a_served_or_unread_type_removes_the_local_record() {
    let setup = Setup::new();
    let locked_record = setup.state.join("authority");
    let stored = fs::read(&locked_record).unwrap();
    let held = setup
        .lock
        .directory()
        .anchored()
        .file_name()
        .and_then(|number| number.to_str()?.parse::<i32>().ok())
        .expect("premise: the held directory's descriptor number");
    let runs = [Ok(libc::FUSE_SUPER_MAGIC), Err(libc::EIO)].map(|answer| {
        HELD_TYPE.set(Some((held, answer)));
        let reader = StandInType::set(held_reads);
        let run = cleanup_run(&setup, &locked_record, Some(&stored), vec![]);
        drop(reader);
        HELD_TYPE.set(None);
        let left = fs::symlink_metadata(&locked_record)
            .err()
            .map(|error| error.kind());
        (run, left)
    });
    let removed = (
        (
            Ok(()),
            Err(AdmissionError::StateDirectory),
            REMOVAL.to_vec(),
            0,
        ),
        Some(io::ErrorKind::NotFound),
    );
    assert_eq!(
        runs,
        [removed.clone(), removed],
        "((the record standing ahead of the retention, the retention, the record steps reached, the scripted \
         outcomes left), the record's read behind it) with the held descriptor read as FUSE and as a failed read"
    );
}

/// A stand-in reader's answer: a file system type, or the error number of a failed read.
pub(crate) type TypeAnswer = Result<super::local_fs::Magic, i32>;

thread_local! {
    /// The device and inode of a directory and the answer [`directory_reads`] gives for a descriptor of it.
    static DIRECTORY_TYPE: std::cell::Cell<Option<((u64, u64), TypeAnswer)>> =
        const { std::cell::Cell::new(None) };
}

fn directory_reads(file: std::os::fd::BorrowedFd<'_>) -> std::io::Result<super::local_fs::Magic> {
    let meta = fs::File::from(file.try_clone_to_owned()?).metadata()?;
    match DIRECTORY_TYPE.get() {
        Some((at, answer)) if at == (meta.dev(), meta.ino()) => {
            answer.map_err(std::io::Error::from_raw_os_error)
        }
        _ => super::local_fs::type_of(file),
    }
}

/// While `Typed` lives, [`directory_reads`] gives its answer for each descriptor of one directory on the calling
/// thread, and every other descriptor reads its own type.
#[must_use]
pub(crate) struct Typed(StandInType);

impl Typed {
    pub(crate) fn new(dir: &Path, answer: TypeAnswer) -> Self {
        let meta = fs::metadata(dir).unwrap();
        let reader = StandInType::set(directory_reads);
        DIRECTORY_TYPE.set(Some(((meta.dev(), meta.ino()), answer)));
        Self(reader)
    }
}

impl Drop for Typed {
    fn drop(&mut self) {
        DIRECTORY_TYPE.set(None);
    }
}

#[test]
#[should_panic(expected = "a thread holds one stand-in type reader at a time")]
fn a_second_stand_in_type_reader_on_one_thread_is_refused() {
    let _first = StandInType::set(directory_reads);
    let _second = Typed::new(Path::new("/"), Ok(libc::XFS_SUPER_MAGIC));
}

/// [`directory_reads`] substitutes `FUSE_SUPER_MAGIC` or `EIO` for a descriptor of one private state directory.
/// `OwnerLock::acquire` returns `PermissionDenied` for either substitution and leaves the directory empty, and
/// takes the lock where the descriptor reads its real type. Where the descriptor reads `TMPFS_MAGIC` it takes the
/// lock and makes the lock's entry: `HeldDirectory::is_local` admits `tmpfs`, which `check_authority_directory`
/// refuses.
#[test]
fn the_owner_lock_refuses_a_held_directory_of_a_served_or_unread_type_ahead_of_its_lock_entry() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let state = crate::scratch::own_dir(&states(owner), "served-lock", 0o700);
    let meta = fs::metadata(&state).unwrap();
    let acquired = |answer: Option<TypeAnswer>| {
        DIRECTORY_TYPE.set(answer.map(|answer| ((meta.dev(), meta.ino()), answer)));
        let reader = StandInType::set(directory_reads);
        let acquired = super::fixture::acquired_once_free(&state)
            .map(drop)
            .map_err(|error| error.kind());
        drop(reader);
        DIRECTORY_TYPE.set(None);
        let listed: Vec<_> = fs::read_dir(&state)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        (acquired, listed)
    };
    // The rows share the directory: the tmpfs row stands ahead of the own-type row, so the entry it lists is
    // the one its own acquisition made.
    let outcomes = [
        acquired(Some(Ok(libc::FUSE_SUPER_MAGIC))),
        acquired(Some(Err(libc::EIO))),
        acquired(Some(Ok(libc::TMPFS_MAGIC))),
        acquired(None),
    ];
    fs::remove_dir_all(&state).unwrap();
    assert_eq!(
        outcomes,
        [
            (Err(std::io::ErrorKind::PermissionDenied), vec![]),
            (Err(std::io::ErrorKind::PermissionDenied), vec![]),
            (Ok(()), vec!["bind.lock".to_owned()]),
            (Ok(()), vec!["bind.lock".to_owned()])
        ],
        "(the acquisition, the state directory's entries) with the held directory read as FUSE, as a failed read, \
         as tmpfs, and as its own type"
    );
}

#[test]
fn the_authority_rule_refuses_a_state_directory_whose_owner_reads_as_the_overflow_user_id() {
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let judged = |overflow: u32| {
        let _overflow =
            super::fixture::StandInOverflow::holding(&setup.root, &format!("{overflow}\n"));
        (
            super::authority_directory(&setup.state),
            setup.lock.check_authority_directory(),
        )
    };
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        [judged(u32::MAX), judged(owner)],
        [(Ok(owner), Ok(owner)), (refused, refused)],
        "(authority_directory, check_authority_directory) with the overflow user ID no file carries, then with \
         the state directory's owner"
    );
}

#[test]
fn the_authority_rule_refuses_an_ancestor_whose_owner_reads_as_the_overflow_user_id() {
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let root = fs::symlink_metadata("/").unwrap();
    assert_eq!(
        root.uid(),
        0,
        "the premise: root owns /, an ancestor of the state directory"
    );
    if owner == 0 {
        super::fixture::not_run(
            "under root the state directory's own owner reads as the overflow user ID 0, so the walk of its ancestors decides nothing",
        );
        return;
    }
    let judged = |overflow: u32| {
        let _overflow =
            super::fixture::StandInOverflow::holding(&setup.root, &format!("{overflow}\n"));
        (
            super::authority_directory(&setup.state),
            setup.lock.check_authority_directory(),
        )
    };
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        [judged(u32::MAX), judged(0)],
        [(Ok(owner), Ok(owner)), (refused, refused)],
        "(authority_directory, check_authority_directory) of a state directory of another user than root, with \
         the overflow user ID no file carries, then with 0, the owner of / above it"
    );
}

#[test]
fn a_fresh_attach_refuses_an_unread_and_a_malformed_overflow_user_id_as_overflow_user() {
    use super::fixture::StandInOverflow;
    use crate::native::{Environment, registration_tests};
    use crate::storage::{ReservationLimits, SpdkConfig, SpdkDisk};
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let before = fs::read(setup.state.join("authority")).unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let limits = ReservationLimits::new(3, 2, 10, 20).unwrap();
    let config = SpdkConfig {
        queue_depth: 8,
        queue_pairs: 1,
        timeout_io_us: Some(1),
        timeout_admin_us: 1,
        slice: None,
    };
    let mut judged = |overflow: StandInOverflow| {
        let judged = (
            super::authority_directory(&setup.state),
            setup.lock.check_authority_directory(),
            SpdkDisk::<crate::storage::device::Spdk>::attach(
                &setup.host.host,
                &setup.lock,
                &Unreached,
                &mut registration,
                config,
                limits,
            )
            .map(drop)
            .map_err(|error| error.to_string()),
        );
        drop(overflow);
        judged
    };
    let refusals = [
        judged(StandInOverflow::reading(&setup.root.join("absent"))),
        judged(StandInOverflow::holding(&setup.root, "65534")),
    ];
    let control = {
        let _overflow = StandInOverflow::holding(&setup.root, &format!("{}\n", u32::MAX));
        (
            super::authority_directory(&setup.state),
            setup.lock.check_authority_directory(),
            setup
                .lock
                .prepare_authority(setup.host(), &Placement)
                .map(drop),
        )
    };
    let refused = (
        Err(AdmissionError::OverflowUser),
        Err(AdmissionError::OverflowUser),
        Err("SpdkAttachError::Authority error=OverflowUser".to_owned()),
    );
    assert_eq!(
        (refusals, control),
        ([refused.clone(), refused], (Ok(owner), Ok(owner), Ok(()))),
        "(authority_directory, check_authority_directory, the attach's printed refusal) with an absent overflow \
         user ID file and with text that lacks its line feed; then (authority_directory, \
         check_authority_directory, prepare_authority) with an ID no file carries"
    );
    assert_eq!(fs::read(setup.state.join("authority")).unwrap(), before);
}

#[test]
fn an_unread_overflow_user_id_refuses_as_overflow_user_ahead_of_the_directory_s_mode() {
    use super::fixture::StandInOverflow;
    let setup = Setup::new();
    fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o755)).unwrap();
    let judged = |overflow: StandInOverflow| {
        let judged = (
            super::authority_directory(&setup.state),
            setup.lock.check_authority_directory(),
        );
        drop(overflow);
        judged
    };
    let unread = judged(StandInOverflow::reading(&setup.root.join("absent")));
    let read = judged(StandInOverflow::holding(
        &setup.root,
        &format!("{}\n", u32::MAX),
    ));
    let overflow = Err(AdmissionError::OverflowUser);
    let directory = Err(AdmissionError::StateDirectory);
    assert_eq!(
        [unread, read],
        [(overflow, overflow), (directory, directory)],
        "(authority_directory, check_authority_directory) of a 0755 state directory with an absent overflow user \
         ID file, then with an ID no file carries"
    );
}

#[test]
fn the_directory_check_refuses_held_metadata_whose_owner_reads_as_the_overflow_user_id() {
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let judged = |overflow: u32| {
        let _overflow =
            super::fixture::StandInOverflow::holding(&setup.root, &format!("{overflow}\n"));
        super::authority::admitted_directory(&setup.state).map(|(owner, _)| owner)
    };
    assert_eq!(
        [judged(u32::MAX), judged(owner)],
        [Ok(owner), Err(AdmissionError::StateDirectory)],
        "admitted_directory of the state directory, with the overflow user ID no file carries, then with the \
         state directory's owner"
    );
}

#[test]
fn the_directory_check_admits_a_private_locked_directory_while_a_stand_in_of_another_mode_holds_its_path()
 {
    use std::os::unix::fs::DirBuilderExt;
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let aside = setup.state.with_extension("aside");
    let stand_in = setup.state.with_extension("stand-in");
    fs::rename(&setup.state, &aside).unwrap();
    fs::DirBuilder::new()
        .mode(0o750)
        .create(&setup.state)
        .unwrap();
    let ran = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let (acted, state, held, away) = (
        std::rc::Rc::clone(&ran),
        setup.state.clone(),
        aside.clone(),
        stand_in.clone(),
    );
    let ahead = super::replay_control::ahead_of("directoryWalk", move || {
        fs::rename(&state, &away).unwrap();
        fs::rename(&held, &state).unwrap();
        acted.set(acted.get() + 1);
    });

    let checked = setup.lock.check_authority_directory();

    drop(ahead);
    if aside.exists() {
        fs::remove_dir(&setup.state).unwrap();
        fs::rename(&aside, &setup.state).unwrap();
    } else {
        fs::remove_dir(&stand_in).unwrap();
    }
    assert_eq!(
        (checked, ran.get()),
        (Ok(owner), 1),
        "(the check, the runs of the act that puts the locked directory back at its path)"
    );
}

/// `directoryWalk` sees `target` at the `parent` path; `directoryIdentity`, behind the walk, puts the original
/// directory back at that path.
struct Detour {
    _walk: super::replay_control::Ahead,
    _back: std::rc::Rc<std::cell::RefCell<Option<super::replay_control::Ahead>>>,
    swaps: std::rc::Rc<std::cell::Cell<usize>>,
}

fn detour(parent: &Path, aside: &Path, target: &Path) -> Detour {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    let (from, held, target) = (parent.to_owned(), aside.to_owned(), target.to_owned());
    let (back, swaps) = (Rc::new(RefCell::new(None)), Rc::new(Cell::new(0)));
    let (slot, swapped) = (Rc::clone(&back), Rc::clone(&swaps));
    let walk = super::replay_control::ahead_of("directoryWalk", move || {
        fs::rename(&from, &held).unwrap();
        std::os::unix::fs::symlink(&target, &from).unwrap();
        swapped.set(swapped.get() + 1);
        let restore = super::replay_control::ahead_of("directoryIdentity", move || {
            fs::remove_file(&from).unwrap();
            fs::rename(&held, &from).unwrap();
        });
        *slot.borrow_mut() = Some(restore);
    });
    Detour {
        _walk: walk,
        _back: back,
        swaps,
    }
}

#[test]
fn the_directory_check_refuses_a_locked_directory_under_run_whose_ancestor_names_another_place_during_the_walk()
 {
    use std::os::unix::fs::DirBuilderExt;
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let elsewhere = Setup::new();
    let name = elsewhere.state.file_name().unwrap().to_owned();
    let own = elsewhere.parent.file_name().unwrap();
    let base = PathBuf::from(format!("/run/user/{owner}")).join(own);
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&base) {
        use std::io::Write;
        let _written = writeln!(
            std::io::stderr(),
            "not run: this user makes no directory under /run: {error}"
        );
        return;
    }
    let (parent, aside) = (base.join("parent"), base.join("parent-aside"));
    let state = parent.join(&name);
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&state)
        .unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let detour = detour(&parent, &aside, elsewhere.state.parent().unwrap());
    let outside = !elsewhere.state.starts_with("/run");
    let checked = lock.check_authority_directory();
    let walks = detour.swaps.get();
    drop(detour);
    let swapped = parent.is_symlink() || aside.exists();
    let walked = fs::symlink_metadata(&parent).is_ok_and(|meta| meta.is_dir());
    drop(lock);
    if parent.is_symlink() {
        fs::remove_file(&parent).unwrap();
    }
    fs::remove_dir_all(&base).unwrap();
    assert!(outside, "the premise: the other place is outside /run");
    assert_eq!(
        (checked, swapped, walked, walks),
        (Err(AdmissionError::StateDirectory), false, true, 0),
        "(the check, the ancestor still swapped, the ancestor a directory, the walks reached ahead of the refusal)"
    );
}

/// `volatile` and `run` name the same stand-in volatile root.
struct VolatileRoot {
    base: PathBuf,
}

impl VolatileRoot {
    fn new() -> Self {
        use std::os::unix::fs::DirBuilderExt;
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let base = crate::scratch::own_dir(&states(owner), "volatile", 0o700);
        let scratch = Self {
            base: fs::canonicalize(base).unwrap(),
        };
        fs::DirBuilder::new()
            .mode(0o700)
            .create(scratch.base.join("volatile"))
            .unwrap();
        std::os::unix::fs::symlink("volatile", scratch.base.join("run")).unwrap();
        scratch
    }

    /// `parent` must be relative to the scratch directory.
    fn state(&self, parent: &str) -> PathBuf {
        use std::os::unix::fs::DirBuilderExt;
        let state = self.base.join(parent).join("state");
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&state)
            .unwrap();
        state
    }

    /// `named` registers `run` and `var/run` as volatile roots for the calling thread.
    fn named(&self) -> Roots {
        Roots::named(vec![self.base.join("run"), self.base.join("var/run")])
    }
}

impl Drop for VolatileRoot {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.base);
        if !std::thread::panicking() {
            removed.unwrap();
        }
    }
}

/// Dropping `Roots` clears the calling thread's stand-in volatile roots.
#[must_use]
pub(crate) struct Roots(std::marker::PhantomData<*const ()>);

impl Roots {
    pub(crate) fn named(roots: Vec<PathBuf>) -> Self {
        assert!(
            super::authority::STAND_IN_ROOTS.with_borrow(Option::is_none),
            "a thread names one list of stand-in roots at a time"
        );
        super::authority::STAND_IN_ROOTS.set(Some(roots));
        Self(std::marker::PhantomData)
    }
}

impl Drop for Roots {
    fn drop(&mut self) {
        let cleared = super::authority::STAND_IN_ROOTS.try_with(|roots| roots.replace(None));
        drop(cleared);
    }
}

#[test]
#[should_panic(expected = "a thread names one list of stand-in roots at a time")]
fn a_second_list_of_stand_in_roots_on_one_thread_is_refused() {
    let _first = Roots::named(Vec::new());
    let _second = Roots::named(Vec::new());
}

/// The registered name `run` links to `volatile`, so the canonical path of a state directory under `volatile`
/// retains the target spelling `volatile`.
#[test]
fn the_authority_rule_refuses_a_directory_under_another_spelling_of_a_volatile_root() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let (aliased, outside) = (scratch.state("volatile"), scratch.state("durable"));
    let inner = scratch.state("volatile/inner");
    std::os::unix::fs::symlink(
        scratch.base.join("volatile/inner"),
        scratch.base.join("linked"),
    )
    .unwrap();
    let linked = scratch.base.join("linked/state");
    let itself = scratch.base.join("volatile");
    let judged =
        || [&aliased, &linked, &itself, &outside].map(|path| super::authority_directory(path));
    let unregistered = judged();
    let roots = scratch.named();
    let registered = judged();
    drop(roots);
    assert_eq!(
        (
            fs::canonicalize(&aliased).unwrap(),
            aliased.starts_with(scratch.base.join("run")),
            fs::canonicalize(&linked).unwrap(),
        ),
        (aliased.clone(), false, inner),
        "the premise: (the canonical path of the directory under `volatile`, it starts with the root's name, \
         the canonical path of the directory behind the link)"
    );
    assert_eq!(
        unregistered,
        [Ok(owner); 4],
        "the control with no stand-in root: (the directory under `volatile`, the directory behind a link that \
         stands outside `volatile`, `volatile` itself, the directory outside it)"
    );
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        registered,
        [refused, refused, refused, Ok(owner)],
        "(the directory under `volatile`, the directory behind a link that stands outside `volatile`, \
         `volatile` itself, the directory outside it)"
    );
}

/// The walk resolves the lock's path to a directory outside `volatile`, which is another directory than the
/// lock's, so the control, which reaches its walk, refuses there; under the stand-in root the check refuses the
/// saved path ahead of its walk.
#[test]
fn the_directory_check_refuses_another_spelling_of_a_volatile_root_ahead_of_a_walk_that_reads_another_place()
 {
    let scratch = VolatileRoot::new();
    let (state, elsewhere) = (scratch.state("volatile/parent"), scratch.state("durable"));
    let (parent, aside) = (
        scratch.base.join("volatile/parent"),
        scratch.base.join("volatile/parent-aside"),
    );
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let checked = || {
        let detour = detour(&parent, &aside, elsewhere.parent().unwrap());
        let checked = lock.check_authority_directory();
        let swaps = detour.swaps.get();
        drop(detour);
        (checked, swaps, parent.is_symlink() || aside.exists())
    };
    let unregistered = checked();
    assert_eq!(
        (lock.state_dir(), unregistered),
        (
            state.as_path(),
            (Err(AdmissionError::StateDirectory), 1, false)
        ),
        "the control with no stand-in root: (the lock's saved path, (the check, whose walk ends at another \
         directory than the lock's, the parent's swaps, the parent still swapped))"
    );
    let roots = scratch.named();
    let registered = checked();
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        registered,
        (Err(AdmissionError::StateDirectory), 0, false),
        "(the check, the parent's swaps, the parent still swapped)"
    );
}

/// The saved path resolves into the stand-in tree. The unregistered control restores the locked directory before
/// `directoryWalk`; the registered check rejects the locked directory before that hook runs.
#[test]
fn the_directory_check_refuses_a_held_directory_below_a_volatile_root_while_a_stand_in_holds_its_path()
 {
    use std::cell::Cell;
    use std::rc::Rc;
    fn put_back(named: &Path, aside: &Path, stand_in: &Path) {
        fs::rename(named, stand_in).unwrap();
        fs::rename(aside, named).unwrap();
    }
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let state = scratch.state("volatile/parent");
    let named = scratch.base.join("volatile");
    let (aside, stand_in) = (scratch.base.join("aside"), scratch.base.join("stand-in"));
    let root = super::HeldDirectory::open(&named).unwrap();
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let checked = || {
        fs::rename(&named, &aside).unwrap();
        scratch.state("volatile/parent");
        let restored = Rc::new(Cell::new(false));
        let (ran, to, from, by) = (
            Rc::clone(&restored),
            named.clone(),
            aside.clone(),
            stand_in.clone(),
        );
        let by_names = super::authority::volatile(lock.state_dir()).map_err(|error| error.kind());
        let back = super::replay_control::ahead_of("directoryWalk", move || {
            put_back(&to, &from, &by);
            ran.set(true);
        });
        let checked = lock.check_authority_directory();
        drop(back);
        if !restored.get() {
            put_back(&named, &aside, &stand_in);
        }
        fs::remove_dir_all(&stand_in).unwrap();
        (by_names, checked, restored.get())
    };
    let unregistered = checked();
    assert_eq!(
        (lock.state_dir(), unregistered),
        (state.as_path(), (Ok(false), Ok(owner), true)),
        "the control with no stand-in root: (the lock's saved path, (the saved path's place by its names, the \
         check, the locked directory put back before the walk))"
    );
    let roots = Roots::named(vec![root.anchored()]);
    let registered = checked();
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        registered,
        (Ok(false), Err(AdmissionError::StateDirectory), false),
        "(the saved path's place by its names, the check, the locked directory put back before the walk)"
    );
}

#[test]
fn the_directory_check_refuses_a_saved_path_that_crosses_a_volatile_root_to_a_held_directory_outside_it()
 {
    use std::cell::Cell;
    use std::rc::Rc;
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let state = scratch.state("volatile/parent");
    let (parent, moved) = (
        scratch.base.join("volatile/parent"),
        scratch.base.join("moved"),
    );
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    fs::rename(&parent, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &parent).unwrap();
    let checked = || {
        let walks = Rc::new(Cell::new(0_usize));
        let walked = Rc::clone(&walks);
        let held = super::authority::held_volatile(lock.directory()).map_err(|error| error.kind());
        let walk = super::replay_control::ahead_of("directoryWalk", move || {
            walked.set(walked.get() + 1);
        });
        let checked = lock.check_authority_directory();
        drop(walk);
        (held, checked, walks.get())
    };
    let unregistered = checked();
    let roots = scratch.named();
    let registered = checked();
    drop(roots);
    let saved = lock.state_dir().to_owned();
    drop(lock);
    drop(live);
    assert_eq!(
        (saved, unregistered),
        (state, (Ok(false), Ok(owner), 1)),
        "the control with no stand-in root: (the lock's saved path, (the held directory's place, the check, \
         the walks the check reached))"
    );
    assert_eq!(
        registered,
        (Ok(false), Err(AdmissionError::StateDirectory), 0),
        "(the held directory's place, the check, the walks the check reached)"
    );
}

#[test]
fn the_directory_check_refuses_a_walk_that_reads_a_place_below_a_volatile_root() {
    use super::authority::{held_volatile, volatile};
    let scratch = VolatileRoot::new();
    let (state, below) = (
        scratch.state("durable/parent"),
        scratch.state("volatile/parent"),
    );
    let (parent, aside) = (
        scratch.base.join("durable/parent"),
        scratch.base.join("durable/parent-aside"),
    );
    let live = super::fixture::Live::enter();
    let lock = OwnerLock::acquire(&state).unwrap();
    let checked = || {
        let early = (
            volatile(lock.state_dir()).map_err(|error| error.kind()),
            held_volatile(lock.directory()).map_err(|error| error.kind()),
        );
        let detour = detour(&parent, &aside, below.parent().unwrap());
        let checked = lock.check_authority_directory();
        let swaps = detour.swaps.get();
        drop(detour);
        let swapped = parent.is_symlink();
        if swapped {
            fs::remove_file(&parent).unwrap();
            fs::rename(&aside, &parent).unwrap();
        }
        (early, checked, swaps, swapped)
    };
    let unregistered = checked();
    assert_eq!(
        (lock.state_dir(), unregistered),
        (
            state.as_path(),
            (
                (Ok(false), Ok(false)),
                Err(AdmissionError::StateDirectory),
                1,
                false
            )
        ),
        "the control with no stand-in root: (the lock's saved path, ((the saved path's place, the held \
         directory's place), the check, whose walk ends at another directory than the lock's behind its path \
         rules, the parent's swaps, the parent still swapped behind the check))"
    );
    let roots = scratch.named();
    let registered = checked();
    drop(roots);
    drop(lock);
    drop(live);
    assert_eq!(
        registered,
        (
            (Ok(false), Ok(false)),
            Err(AdmissionError::StateDirectory),
            1,
            true
        ),
        "((the saved path's place, the held directory's place), the check, the parent's swaps, the parent \
         still swapped behind the check)"
    );
}

#[test]
fn the_authority_rule_skips_an_absent_root_and_refuses_on_any_other_failed_lookup() {
    use super::authority::volatile;
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let (state, below) = (scratch.state("durable"), scratch.state("volatile"));
    private(&scratch.base.join("file"), b"");
    let judged = |roots: &[&str], path: &Path| {
        let roots = Roots::named(roots.iter().map(|root| scratch.base.join(root)).collect());
        let judged = (
            volatile(path).map_err(|error| error.kind()),
            super::authority_directory(path),
        );
        drop(roots);
        judged
    };
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        judged(&["absent", "absent/run"], &state),
        (Ok(false), Ok(owner)),
        "roots that lead to no entry: (the path's place, the rule)"
    );
    assert_eq!(
        [
            judged(&["absent", "run"], &below),
            judged(&["durable", "run"], &below)
        ],
        [(Ok(true), refused); 2],
        "a second root that leads to a directory above the path, behind a first root that leads to no entry \
         and behind one that leads to another directory: (the path's place, the rule)"
    );
    assert_eq!(
        [
            judged(&["file/run"], &state),
            judged(&["absent", "file/run"], &state),
            judged(&["volatile", "file/run"], &state),
        ],
        [(Err(io::ErrorKind::NotADirectory), refused); 3],
        "a root below a regular file, alone, behind a root that leads to no entry and behind one that leads \
         to another directory: (the path's place, the rule)"
    );
    assert_eq!(
        judged(&["run"], &scratch.base.join("durable/absent/state")).0,
        Err(io::ErrorKind::NotFound),
        "the place of a path below an absent directory"
    );
}

#[test]
fn the_authority_rule_names_run_and_var_run() {
    use super::authority::{named_volatile, volatile};
    let under = [
        "/run",
        "/run/kestrike",
        "/var/run",
        "/var/run/kestrike/state",
    ];
    let outside = [
        "/",
        "/var",
        "/var/lib/kestrike",
        "/runx",
        "/runx/kestrike",
        "/var/runx",
        "/var/runx/kestrike",
    ];
    let named = (
        under.map(|path| named_volatile(Path::new(path))),
        outside.map(|path| named_volatile(Path::new(path))),
    );
    assert_eq!(
        named,
        ([true; 4], [false; 7]),
        "with no stand-in root, the prefix check of (each root and a path under it, the directories above \
         the roots, a path under `/var` outside `/var/run`, and names that start with a root's text)"
    );
    let placed = under.map(|path| volatile(Path::new(path)).map_err(|error| error.kind()));
    assert_eq!(
        placed,
        [Ok(true); 4],
        "with no stand-in root, the place of each root and of a path under it"
    );
}

#[test]
fn the_authority_rule_admits_a_directory_whose_name_starts_with_the_text_of_a_root_s_name() {
    use super::authority::volatile;
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let scratch = VolatileRoot::new();
    let below = scratch.state("volatile");
    let named = scratch.base.join("run/state");
    let beside = scratch.state("runx");
    let roots = scratch.named();
    let judged = [&named, &below, &beside].map(|path| {
        (
            volatile(path).map_err(|error| error.kind()),
            super::authority_directory(path),
        )
    });
    drop(roots);
    let refused = (Ok(true), Err(AdmissionError::StateDirectory));
    assert_eq!(
        judged,
        [refused, refused, (Ok(false), Ok(owner))],
        "with `run` registered, (the place, the rule) of (a path spelled through `run`, the same directory \
         spelled through `volatile`, a directory under `runx` beside `run`)"
    );
}

#[test]
fn the_held_reading_matches_a_root_s_directory_and_the_directories_below_it() {
    use super::authority::held_volatile;
    let scratch = VolatileRoot::new();
    let (below, outside) = (scratch.state("volatile"), scratch.state("durable"));
    let read = || {
        [&scratch.base.join("volatile"), &below, &outside].map(|path| {
            let held = super::HeldDirectory::open(path).unwrap();
            held_volatile(&held).map_err(|error| error.kind())
        })
    };
    let unregistered = read();
    let roots = scratch.named();
    let registered = read();
    drop(roots);
    scratch.state("elsewhere");
    let roots = Roots::named(vec![
        scratch.base.join("elsewhere"),
        scratch.base.join("run"),
    ]);
    let second = read();
    drop(roots);
    assert_eq!(
        (unregistered, registered, second),
        (
            [Ok(false); 3],
            [Ok(true), Ok(true), Ok(false)],
            [Ok(true), Ok(true), Ok(false)]
        ),
        "(with no stand-in root, with `run` registered, with `run` registered behind a root that leads to \
         another directory) the places of (`volatile` itself, a directory below it, a directory outside it)"
    );
}

#[test]
fn the_held_reading_stops_at_its_bound_and_returns_a_failed_lookup() {
    use super::authority::{held_volatile, held_within};
    let scratch = VolatileRoot::new();
    let state = scratch.state("durable");
    let held = super::HeldDirectory::open(&state).unwrap();
    let roots = Roots::named(vec![scratch.base.join("absent")]);
    let bounded = held_within(&held, 2).map_err(|error| error.raw_os_error());
    let whole = held_volatile(&held).map_err(|error| error.kind());
    let sealed = [state.as_path(), state.parent().unwrap()].map(|directory| {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o000)).unwrap();
        let searched = fs::symlink_metadata(directory.join("absent"))
            .map(drop)
            .map_err(|error| error.kind());
        let read = held_volatile(&held).map_err(|error| error.kind());
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
        (searched, read)
    });
    drop(roots);
    assert_eq!(
        (bounded, whole),
        (Err(Some(libc::ENAMETOOLONG)), Ok(false)),
        "a directory three or more directories below the root: (its place read over two directories, its \
         place read to the root)"
    );
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let root = unsafe { libc::geteuid() } == 0;
    let denied = (
        Err(io::ErrorKind::PermissionDenied),
        Err(io::ErrorKind::PermissionDenied),
    );
    let mut skipped = false;
    for (row, read) in ["the held directory", "the directory above it"]
        .into_iter()
        .zip(sealed)
    {
        if root && read.0 == Err(io::ErrorKind::NotFound) {
            skipped = true;
            continue;
        }
        assert_eq!(
            read, denied,
            "with {row} at mode 000: (the premise, this process's lookup of a name in that directory, the \
             held directory's place)"
        );
    }
    if skipped {
        super::fixture::not_run(
            "root searches a directory of mode 0o000, so no lookup from the held directory fails",
        );
    }
}

#[test]
fn the_held_reading_opens_one_parent_for_each_level_and_returns_a_refused_open() {
    use super::authority::held_by;
    let scratch = VolatileRoot::new();
    let state = scratch.state("durable");
    let held = super::HeldDirectory::open(&state).unwrap();
    let roots = Roots::named(vec![scratch.base.join("absent")]);
    let bounded = [0, 1, 2].map(|levels| {
        let mut opens = 0;
        let read = held_by(&held, levels, |directory| {
            opens += 1;
            directory.parent()
        });
        (read.map_err(|error| error.raw_os_error()), opens)
    });
    let refused = [1, 2].map(|at| {
        let mut opens = 0;
        let read = held_by(&held, usize::MAX, |directory| {
            opens += 1;
            if opens == at {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            directory.parent()
        });
        read.map_err(|error| error.kind())
    });
    drop(roots);
    let full = Err(Some(libc::ENAMETOOLONG));
    assert_eq!(
        bounded,
        [(full, 0), (full, 1), (full, 2)],
        "a directory three or more directories below the root, read over (no level, one, two): (its place, \
         the opens of `..`)"
    );
    assert_eq!(
        refused,
        [Err(io::ErrorKind::PermissionDenied); 2],
        "the place where the (first, second) open of `..` is refused"
    );
}

struct Aside {
    state: PathBuf,
    aside: PathBuf,
}

impl Aside {
    fn of(setup: &Setup) -> Self {
        let aside = setup.state.with_extension("aside");
        fs::rename(&setup.state, &aside).unwrap();
        Self {
            state: setup.state.clone(),
            aside,
        }
    }

    fn cleared(&self) -> io::Result<()> {
        match fs::symlink_metadata(&self.state) {
            Ok(entry) if entry.is_dir() => {
                for entry in fs::read_dir(&self.state)? {
                    fs::remove_file(entry?.path())?;
                }
                fs::remove_dir(&self.state)
            }
            Ok(_) => fs::remove_file(&self.state),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        let restored = self
            .cleared()
            .and_then(|()| fs::rename(&self.aside, &self.state));
        if !std::thread::panicking() {
            restored.unwrap();
        }
    }
}

/// The names of the entries of `directory`, in name order.
pub(crate) fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A stand-in directory for a setup's state path. `re_point` moves the locked directory aside and puts the
/// stand-in at the path, as a link to it or as the directory itself; `restore` removes the stand-in and moves the
/// locked directory back.
#[derive(Clone)]
struct StandIn {
    state: PathBuf,
    aside: PathBuf,
    stand_in: PathBuf,
    link: bool,
}

impl StandIn {
    const ROWS: [(&str, bool); 2] = [
        ("a link to a stand-in", true),
        ("a stand-in directory", false),
    ];

    fn new(setup: &Setup, link: bool) -> Self {
        use std::os::unix::fs::DirBuilderExt;
        let stand_in = setup.state.with_extension("stand-in");
        fs::DirBuilder::new().mode(0o700).create(&stand_in).unwrap();
        Self {
            state: setup.state.clone(),
            aside: setup.state.with_extension("aside"),
            stand_in,
            link,
        }
    }

    fn re_point(&self) {
        fs::rename(&self.state, &self.aside).unwrap();
        if self.link {
            std::os::unix::fs::symlink(&self.stand_in, &self.state).unwrap();
        } else {
            fs::rename(&self.stand_in, &self.state).unwrap();
        }
    }

    /// Registers the re-point for the moment the lock's directory check has passed.
    fn behind_the_check(&self) -> super::replay_control::Ahead {
        let stand_in = self.clone();
        super::replay_control::ahead_of("directoryChecked", move || stand_in.re_point())
    }

    /// Registers the re-point for the moment the second directory check from now has passed: the act behind the
    /// first check registers the re-point behind the next one.
    fn behind_the_second_check(&self) -> impl Sized {
        let second = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (slot, stand_in) = (std::rc::Rc::clone(&second), self.clone());
        let first = super::replay_control::ahead_of("directoryChecked", move || {
            *slot.borrow_mut() = Some(stand_in.behind_the_check());
        });
        (first, second)
    }

    /// The names the stand-in holds, sorted.
    fn names(&self) -> Vec<String> {
        names_in(&self.state)
    }

    fn restore(&self) {
        if self.link {
            fs::remove_file(&self.state).unwrap();
            fs::remove_dir_all(&self.stand_in).unwrap();
        } else {
            fs::remove_dir_all(&self.state).unwrap();
        }
        fs::rename(&self.aside, &self.state).unwrap();
    }
}

/// The lock's record reads, writes and removals act in the directory the lock holds. Each row re-points the state
/// path at a stand-in once the directory check has passed and ahead of the act. A retention writes its marker in
/// the locked directory and leaves the stand-in empty, so a restart on the restored path reads the attachment as
/// retained. A local record read returns the locked directory's record.
#[test]
fn a_state_path_re_pointed_behind_the_directory_check_leaves_each_record_act_in_the_locked_directory()
 {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::restart::LocalSource;
    let marker =
        super::authority::refusal_name(record().binding(), record().pair().key.incarnation());
    for (row, link) in StandIn::ROWS {
        let setup = Setup::new();
        let stand_in = StandIn::new(&setup, link);
        let ahead = stand_in.behind_the_check();
        let retained = fresh_records(&setup).retain_refusal(&record());
        drop(ahead);
        let (planted, kept) = (stand_in.names(), fs::read(stand_in.aside.join(&marker)));
        stand_in.restore();
        assert_eq!(retained, Ok(()), "{row}");
        assert_eq!(
            kept.ok().map(|bytes| LocalRecord::decode(&bytes)),
            Some(Ok(record())),
            "{row}: the locked directory holds the marker"
        );
        assert_eq!(planted, [""; 0], "{row}: the stand-in stays empty");
        assert_eq!(
            setup.lock.local(),
            Err(Local::Retained),
            "{row}: a restart on the restored path reads the retention"
        );

        let setup = Setup::new();
        let stand_in = StandIn::new(&setup, link);
        private(
            &stand_in.stand_in.join("authority"),
            &other_record().encode().unwrap(),
        );
        let ahead = stand_in.behind_the_check();
        let read = setup.lock.local();
        drop(ahead);
        stand_in.restore();
        assert_eq!(
            read,
            Ok(record()),
            "{row}: the read returns the locked directory's record"
        );
    }
}

/// The hold's write, probe and removal act in the directory the lock holds. The write runs one directory check,
/// the probe and the removal two, and the state path is re-pointed at an empty stand-in behind the last of them.
/// The write lands in the locked directory and leaves the stand-in empty. The probe finds the locked directory's
/// hold where the stand-in has none, so the exclusion reads as standing. The removal unlinks the locked
/// directory's hold.
#[test]
fn a_state_path_re_pointed_behind_the_directory_check_leaves_the_hold_s_acts_in_the_locked_directory()
 {
    let hold =
        super::authority::unconfirmed_name(record().binding(), record().pair().key.incarnation());
    for (row, link) in StandIn::ROWS {
        let setup = Setup::new();
        let stand_in = StandIn::new(&setup, link);
        let ahead = stand_in.behind_the_check();
        let written = fresh_records(&setup).hold(&record());
        drop(ahead);
        let (planted, kept) = (stand_in.names(), fs::read(stand_in.aside.join(&hold)));
        stand_in.restore();
        assert_eq!(written, Ok(()), "{row}");
        assert_eq!(
            kept.ok().map(|bytes| LocalRecord::decode(&bytes)),
            Some(Ok(record())),
            "{row}: the locked directory holds the hold"
        );
        assert_eq!(planted, [""; 0], "{row}: the stand-in stays empty");

        let stand_in = StandIn::new(&setup, link);
        let ahead = stand_in.behind_the_second_check();
        let held = setup.lock.held(&record());
        drop(ahead);
        let re_pointed = stand_in.aside.exists();
        stand_in.restore();
        assert!(
            re_pointed,
            "{row}: the premise: the probe ran behind the re-point"
        );
        assert_eq!(
            held,
            Ok(true),
            "{row}: the probe reads the locked directory"
        );

        let stand_in = StandIn::new(&setup, link);
        let sync_of_the_stand_in = sync_failure_of(&stand_in.stand_in);
        SCRIPT.set(Some(Script {
            outcomes: vec![(RecordStep::DirectorySync, sync_of_the_stand_in)],
            reached: vec![],
            observe: Box::new(|_| {}),
        }));
        let ahead = stand_in.behind_the_second_check();
        let released = setup.lock.release_held(&record());
        drop(ahead);
        let reached = SCRIPT.take().unwrap().reached;
        let locked = fs::symlink_metadata(stand_in.aside.join(&hold))
            .err()
            .map(|error| error.kind());
        stand_in.restore();
        assert!(
            reached.contains(&(RecordStep::DirectorySync, Some(Scripted::Pass))),
            "{row}: the premise: a directory sync consumed the stand-in's failure and synced another directory: {reached:?}"
        );
        assert_eq!(released, Ok(()), "{row}");
        assert_eq!(
            locked,
            Some(io::ErrorKind::NotFound),
            "{row}: the locked directory's hold is removed"
        );
        assert_eq!(setup.lock.held(&record()), Ok(false), "{row}");
    }
}

/// A removal counts an absent record as removed only behind a sync of the locked directory, and an open or sync
/// of that directory that fails refuses with `DurableWrite` whatever its errno. The retention rows fail the
/// directory check through the directory's mode, so the retention's own error is `StateDirectory` and the cleanup's
/// is `DurableWrite`.
#[test]
fn a_removal_counts_an_absent_record_as_removed_only_behind_a_sync_of_the_locked_directory() {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::restart::LocalSource;

    let setup = Setup::new();
    fs::remove_file(setup.state.join("authority")).unwrap();
    assert_eq!(
        refused_check(&setup, vec![]),
        (Err(AdmissionError::StateDirectory), REMOVAL.to_vec()),
        "an absent record: the cleanup syncs the directory and the retention's error stands"
    );
    assert_eq!(
        refused_check(
            &setup,
            vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))]
        ),
        (
            Err(unwritten(
                LocalEntry::Authority,
                LocalStep::Removal,
                libc::EIO
            )),
            REMOVAL.to_vec()
        ),
        "an absent record whose directory sync fails"
    );
    for (step, reached) in [
        (RecordStep::DirectoryOpen, &REMOVAL[..2]),
        (RecordStep::DirectorySync, &REMOVAL[..]),
    ] {
        let setup = Setup::new();
        assert_eq!(
            refused_check(&setup, vec![(step, Scripted::Errno(libc::ENOENT))]),
            (
                Err(unwritten(
                    LocalEntry::Authority,
                    LocalStep::Removal,
                    libc::ENOENT
                )),
                reached.to_vec()
            ),
            "{step:?}: ENOENT behind the unlink is no absent record"
        );
        assert!(!setup.state.join("authority").exists(), "{step:?}");
        assert_eq!(
            refused_check(&setup, vec![]),
            (Err(AdmissionError::StateDirectory), REMOVAL.to_vec()),
            "{step:?}: the retry, with the record absent, reaches the sync"
        );
    }
}

/// The lock reads the mappings record of the directory it holds. The state path is re-pointed, as a link and as a
/// directory, at a stand-in that holds another valid record; the read returns the locked directory's record.
#[test]
fn the_owner_lock_reads_the_mappings_of_the_directory_it_holds_behind_a_re_pointed_state_path() {
    for (row, link) in StandIn::ROWS {
        let setup = Setup::new();
        let stand_in = StandIn::new(&setup, link);
        let other = mappings_tests::sample(Some("another-driver"));
        other.write(&stand_in.stand_in.join("mappings")).unwrap();
        stand_in.re_point();
        let named = Mappings::read(&setup.state.join("mappings"));
        let read = setup.lock.mappings();
        stand_in.restore();
        assert_eq!(
            named.unwrap(),
            other,
            "{row}: the premise: the path names the stand-in's record"
        );
        assert_eq!(read.unwrap(), mappings_tests::sample(None), "{row}");
    }
}

/// The binding is the admission's: instance metadata that names another instance refuses it, where the verified
/// assignment alone would give the same binding. The pair is of one read: the assignment beside the binding is
/// the verified one.
#[test]
fn the_public_reads_return_the_verified_assignment_and_the_admitted_binding_and_write_nothing() {
    use crate::failover::record::Binding;
    struct Elsewhere;
    impl Metadata for Elsewhere {
        fn get(&self, path: &str) -> io::Result<String> {
            assert_eq!(path, "instance-id");
            Ok("i-0fffffffffffffff0".into())
        }
    }
    let setup = Setup::new();
    let before = (
        snapshot(&setup),
        marker_files(&setup),
        hold_files(&setup),
        entry_names(&setup),
    );
    let steps = reached(|| {
        assert_eq!(setup.lock.verified_assignment(), Ok(assignment()));
        assert_eq!(
            setup.lock.admitted_binding(setup.host(), &Placement),
            Ok((assignment(), record().binding().clone()))
        );
        assert_eq!(
            setup.lock.admitted_binding(setup.host(), &Elsewhere),
            Err(AdmissionError::Instance)
        );
    });
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(
        (
            snapshot(&setup),
            marker_files(&setup),
            hold_files(&setup),
            entry_names(&setup)
        ),
        before
    );
    // A state directory with no authority record, where the fresh records take the binding: the binding is the
    // signed assignment's instance, volume and attachment, and the read leaves the record absent.
    let fresh = Setup::new();
    fs::remove_file(fresh.state.join("authority")).unwrap();
    let standing = entry_names(&fresh);
    let signed = sample();
    let named = Binding {
        instance: signed.instance,
        volume: signed.volume,
        attachment: signed.attachment,
    };
    let steps = reached(|| {
        assert_eq!(
            fresh.lock.admitted_binding(fresh.host(), &Placement),
            Ok((assignment(), named))
        );
    });
    assert!(steps.is_empty(), "{steps:?}");
    assert!(!fresh.state.join("authority").exists());
    assert_eq!(entry_names(&fresh), standing);
}

/// The names of the state directory's entries, in name order: a file a read left behind is a new name.
fn entry_names(setup: &Setup) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(&setup.state)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

/// The reads take the host key and the assignment behind the directory check, as the admission does: a state
/// directory its group and others can read is refused as `StateDirectory` and one with no host key as `HostKey`,
/// each before the instance metadata is asked, with no write step and the directory's entries as they stood.
#[test]
fn the_public_reads_refuse_a_public_state_directory_and_an_absent_host_key_before_the_metadata() {
    type Fault<'a> = &'a dyn Fn(&Path);
    let cases: [(&str, Fault<'_>, AdmissionError); 2] = [
        (
            "a state directory open to its group and to others",
            &|state| fs::set_permissions(state, fs::Permissions::from_mode(0o755)).unwrap(),
            AdmissionError::StateDirectory,
        ),
        (
            "no host key",
            &|state| fs::remove_file(state.join("host.key")).unwrap(),
            AdmissionError::HostKey,
        ),
    ];
    for (name, fault, refused) in cases {
        let setup = Setup::new();
        fault(&setup.state);
        let before = (snapshot(&setup), entry_names(&setup));
        let steps = reached(|| {
            assert_eq!(setup.lock.verified_assignment(), Err(refused), "{name}");
            assert_eq!(
                setup.lock.admitted_binding(setup.host(), &Unreached),
                Err(refused),
                "{name}"
            );
        });
        assert!(steps.is_empty(), "{name}: {steps:?}");
        assert_eq!((snapshot(&setup), entry_names(&setup)), before, "{name}");
    }
}

/// The pair is of one read by count: each admitted binding asks the held directory's reader for the `assignment`
/// file once, so no second read can pair the binding with an assignment written in between. The verified
/// assignment's own read shows that the count sees a read. Where a second signed assignment of the same instance
/// and volume takes the file's place, the next pair is that assignment with the binding of its attachment, again
/// from one read, so nothing of a pair is an earlier file's.
#[test]
fn the_public_reads_read_the_assignment_once_for_each_admitted_binding() {
    use super::authority::ASSIGNMENT_READS;
    use crate::failover::identity::Incarnation;
    use crate::failover::record::Binding;
    let setup = Setup::new();
    for call in 1..=3 {
        let before = ASSIGNMENT_READS.get();
        assert_eq!(
            setup.lock.admitted_binding(setup.host(), &Placement),
            Ok((assignment(), record().binding().clone())),
            "call {call}"
        );
        assert_eq!(ASSIGNMENT_READS.get() - before, 1, "call {call}");
    }
    let before = ASSIGNMENT_READS.get();
    assert_eq!(setup.lock.verified_assignment(), Ok(assignment()));
    assert_eq!(ASSIGNMENT_READS.get() - before, 1);
    let fresh = Setup::new();
    fs::remove_file(fresh.state.join("authority")).unwrap();
    let second = Assignment {
        attachment: "attach-2".into(),
        incarnation: Incarnation::new(3).unwrap(),
        ..sample()
    };
    assert_ne!(verified(&second), assignment());
    for signed in [sample(), second] {
        fs::remove_file(fresh.state.join("assignment")).unwrap();
        private(
            &fresh.state.join("assignment"),
            &signed.sign(&HOST_KEY).unwrap(),
        );
        let named = Binding {
            instance: signed.instance.clone(),
            volume: signed.volume.clone(),
            attachment: signed.attachment.clone(),
        };
        let before = ASSIGNMENT_READS.get();
        assert_eq!(
            fresh.lock.admitted_binding(fresh.host(), &Placement),
            Ok((verified(&signed), named)),
            "{}",
            signed.attachment
        );
        assert_eq!(ASSIGNMENT_READS.get() - before, 1, "{}", signed.attachment);
    }
}

/// The keyed read returns the bytes of `host.key` beside the assignment that verified under them, from one read
/// of the `host.key` file and one of the `assignment` file, and with no write step. Behind another key in
/// `host.key` the stored assignment does not verify and the read returns no key; behind an assignment signed
/// under that key, the pair is that key with that assignment. A read that verified the assignment in one pass
/// and took the key from a second read through the lock's reader, or that returned a key it had kept, fails
/// here.
#[test]
fn the_keyed_read_returns_the_host_key_its_assignment_verified_under_from_one_read() {
    use super::authority::{ASSIGNMENT_READS, KEY_READS};
    use crate::failover::assignment::AssignmentError;
    const OTHER_KEY: [u8; 32] = [0x24; 32];
    let setup = Setup::new();
    let before = (snapshot(&setup), entry_names(&setup));
    let reads = (KEY_READS.get(), ASSIGNMENT_READS.get());
    let steps = reached(|| {
        assert_eq!(setup.lock.keyed_assignment(), Ok((HOST_KEY, assignment())));
    });
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(
        (KEY_READS.get() - reads.0, ASSIGNMENT_READS.get() - reads.1),
        (1, 1)
    );
    assert_eq!((snapshot(&setup), entry_names(&setup)), before);
    fs::remove_file(setup.state.join("host.key")).unwrap();
    private(&setup.state.join("host.key"), &OTHER_KEY);
    assert_eq!(
        setup.lock.keyed_assignment(),
        Err(AdmissionError::Assignment(AssignmentError::Tag))
    );
    fs::remove_file(setup.state.join("assignment")).unwrap();
    private(
        &setup.state.join("assignment"),
        &sample().sign(&OTHER_KEY).unwrap(),
    );
    let (key, read) = setup.lock.keyed_assignment().unwrap();
    assert_eq!(key, OTHER_KEY);
    assert_eq!(read.fields(), &sample());
}

/// A forged assignment names another volume under the tag the issuer gave the sample; an unsigned one carries a
/// zero tag. Each refusal returns before the instance metadata is asked, and writes nothing.
#[test]
fn the_public_reads_refuse_a_forged_an_unsigned_and_an_absent_assignment_before_the_metadata() {
    use crate::failover::assignment::AssignmentError;
    let signed = sample().sign(&HOST_KEY).unwrap();
    let tag = signed.len() - 32;
    let unsigned = [&signed[..tag], &[0; 32]].concat();
    let renamed = Assignment {
        volume: "vol-0fffffffffffffff0".into(),
        ..sample()
    };
    let forged = [&renamed.sign(&HOST_KEY).unwrap()[..tag], &signed[tag..]].concat();
    let cases = [
        ("forged", Some(forged), AssignmentError::Tag),
        (
            "signed under another key",
            Some(sample().sign(&[0x24; 32]).unwrap()),
            AssignmentError::Tag,
        ),
        ("unsigned", Some(unsigned), AssignmentError::Tag),
        (
            "cut short of its tag",
            Some(signed[..tag].to_vec()),
            AssignmentError::Length,
        ),
        ("absent", None, AssignmentError::Length),
    ];
    for (name, bytes, error) in cases {
        let setup = Setup::new();
        fs::remove_file(setup.state.join("assignment")).unwrap();
        if let Some(bytes) = bytes {
            private(&setup.state.join("assignment"), &bytes);
        }
        let refused = AdmissionError::Assignment(error);
        let before = (
            snapshot(&setup),
            marker_files(&setup),
            hold_files(&setup),
            entry_names(&setup),
        );
        let steps = reached(|| {
            assert_eq!(setup.lock.verified_assignment(), Err(refused), "{name}");
            assert_eq!(
                setup.lock.admitted_binding(setup.host(), &Unreached),
                Err(refused),
                "{name}"
            );
        });
        assert!(steps.is_empty(), "{name}: {steps:?}");
        assert_eq!(
            (
                snapshot(&setup),
                marker_files(&setup),
                hold_files(&setup),
                entry_names(&setup)
            ),
            before,
            "{name}"
        );
    }
}

#[test]
fn an_authority_write_over_a_cut_staging_record_answers_durable_write_and_the_open_names_it() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let state = crate::scratch::own_dir(&states(owner), "staged", 0o700);
    super::prepare_state_dir(&state, owner).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    mappings_tests::sample(None)
        .write(&state.join("mappings"))
        .unwrap();
    let cut = &record().encode().unwrap()[..100];
    private(&state.join("authority.tmp"), cut);
    let mut lock = OwnerLock::acquire(&state).unwrap();
    let kept: Vec<String> = lock.take_kept().iter().map(ToString::to_string).collect();
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let written = lock.persist_local(&record());
    let reached = SCRIPT.take().unwrap().reached;
    let left = (
        fs::read(state.join("authority.tmp")).unwrap(),
        state.join("authority").exists(),
    );
    drop(lock);
    fs::remove_dir_all(&state).unwrap();
    assert_eq!(
        kept,
        ["kept the staging entry \"authority.tmp\": bytes its record's proof refuses"]
    );
    assert_eq!(
        written,
        Err(unwritten_by(
            LocalEntry::Staged,
            LocalStep::Write,
            IoCause::Kind(io::ErrorKind::AlreadyExists)
        ))
    );
    assert_eq!(
        reached.last(),
        Some(&(RecordStep::Link, None)),
        "{reached:?}"
    );
    assert!(
        !reached.contains(&(RecordStep::Rename, None)),
        "{reached:?}"
    );
    assert_eq!(left, (cut.to_vec(), false), "(the staged bytes, a record)");
}

/// A reboot that discards a tmpfs or ramfs state directory loses the `authority` record, and a host behind a
/// committed `E = 0` then fails admission on both the connect and fresh paths. The state directory checks reject
/// tmpfs and ramfs to prevent that loss.
#[test]
fn a_lost_authority_record_behind_a_simulated_e_0_commit_refuses_the_connect_and_the_fresh_path() {
    let mut setup = Setup::earlier();
    let (committed, cas, _) = setup.fresh(0);
    assert_eq!((committed, cas), (Ok(()), vec!["record", "cas"]));
    assert!(drawn(&local(&setup).unwrap()));
    setup
        .prepare()
        .expect("premise: the connect preparation admits the record the fresh path wrote");
    fs::remove_file(setup.state.join("authority")).unwrap();
    assert_eq!(setup.prepare().unwrap_err(), AdmissionError::Record);
    for attempt in [1, 7] {
        let (refused, cas, steps) = setup.fresh(attempt);
        assert_eq!(
            (refused, cas, steps),
            (
                Err(FreshError::Admission(AdmissionError::AttemptConsumed)),
                vec![],
                vec![]
            ),
            "E = {attempt}"
        );
    }
    assert!(!setup.state.join("authority").exists());
    assert!(!setup.state.join("authority.tmp").exists());
}

/// The type override uses the state directory's device and inode so both checks see the same file system type.
#[test]
fn both_state_directory_checks_refuse_a_tmpfs_and_a_ramfs_state_directory() {
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let checked = |answer: TypeAnswer| {
        let _typed = Typed::new(&setup.state, answer);
        (
            super::authority_directory(&setup.state),
            setup.lock.check_authority_directory(),
        )
    };
    let (admitted, refused) = (
        (Ok(owner), Ok(owner)),
        (
            Err(AdmissionError::StateDirectory),
            Err(AdmissionError::StateDirectory),
        ),
    );
    assert_eq!(
        [
            checked(Ok(libc::XFS_SUPER_MAGIC)),
            checked(Ok(libc::TMPFS_MAGIC)),
            checked(Ok(super::authority::RAMFS_MAGIC)),
            checked(Ok(libc::EXT4_SUPER_MAGIC)),
        ],
        [admitted, refused, refused, admitted],
        "(the path's rule, the held directory's check) with the directory read as XFS, tmpfs, ramfs and ext4"
    );
}

#[test]
fn the_type_rule_refuses_tmpfs_ramfs_and_a_failed_read_and_admits_a_disk_file_system() {
    let rule = |kind: Result<super::local_fs::Magic, i32>| {
        super::authority::durable_type(kind.map_err(std::io::Error::from_raw_os_error))
    };
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        [
            rule(Ok(0x0102_1994)),
            rule(Ok(0x8584_58f6)),
            rule(Err(libc::EIO)),
            rule(Ok(0x5846_5342)),
            rule(Ok(0xef53)),
        ],
        [refused, refused, refused, Ok(()), Ok(())],
        "tmpfs, ramfs, a failed read, XFS and ext4"
    );
}

/// The path rule requires the state path to name the checked directory directly when opened.
#[test]
fn the_path_rule_refuses_a_state_directory_replaced_between_its_check_and_its_open() {
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let meta = fs::metadata(&setup.state).unwrap();
    let aside = setup.state.with_extension("aside");
    let swapped = |put: Put| {
        let at = (meta.dev(), meta.ino());
        SWAP.set(Some((at, setup.state.clone(), aside.clone(), put)));
        let reader = StandInType::set(swapping_reads);
        let swapped = super::authority_directory(&setup.state);
        drop(reader);
        assert!(
            SWAP.take().is_none(),
            "premise: the walk read the state directory's type"
        );
        match put {
            Put::Directory => fs::remove_dir(&setup.state).unwrap(),
            Put::Link => fs::remove_file(&setup.state).unwrap(),
        }
        fs::rename(&aside, &setup.state).unwrap();
        swapped
    };
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        [swapped(Put::Directory), swapped(Put::Link)],
        [refused, refused],
        "another directory, then a link to the checked one, at the path behind the walk"
    );
    assert_eq!(super::authority_directory(&setup.state), Ok(owner));
}

#[derive(Clone, Copy)]
enum Put {
    Directory,
    Link,
}

type Swap = ((u64, u64), PathBuf, PathBuf, Put);

thread_local! {
    static SWAP: std::cell::RefCell<Option<Swap>> = const { std::cell::RefCell::new(None) };
}

fn swapping_reads(file: std::os::fd::BorrowedFd<'_>) -> std::io::Result<super::local_fs::Magic> {
    use std::os::unix::fs::DirBuilderExt;
    let meta = fs::File::from(file.try_clone_to_owned()?).metadata()?;
    let due = SWAP.with_borrow(|swap| {
        swap.as_ref()
            .is_some_and(|(at, _, _, _)| *at == (meta.dev(), meta.ino()))
    });
    if due && let Some((_, state, aside, put)) = SWAP.take() {
        fs::rename(&state, &aside)?;
        match put {
            Put::Directory => fs::DirBuilder::new().mode(0o700).create(&state)?,
            Put::Link => std::os::unix::fs::symlink(&aside, &state)?,
        }
    }
    super::local_fs::type_of(file)
}

/// The device and inode of a directory, whether a type read of it outside the walk fails, and the number of
/// such reads so far.
type Own = ((u64, u64), bool, usize);

thread_local! {
    static OWN: std::cell::Cell<Option<Own>> = const { std::cell::Cell::new(None) };
    static WALKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The test's `OPENED` hook sets `WALKED`, marking the next `own_reads` call as a walk read. `own_reads` counts
/// every other type read of the tracked directory and returns `EIO` for those reads when `fails` is true.
fn own_reads(file: std::os::fd::BorrowedFd<'_>) -> std::io::Result<super::local_fs::Magic> {
    let walked = WALKED.replace(false);
    let meta = fs::File::from(file.try_clone_to_owned()?).metadata()?;
    let Some((at, fails, seen)) = OWN.get().filter(|(at, ..)| *at == (meta.dev(), meta.ino()))
    else {
        return super::local_fs::type_of(file);
    };
    if walked {
        return Ok(libc::XFS_SUPER_MAGIC);
    }
    OWN.set(Some((at, fails, seen + 1)));
    match fails {
        true => Err(std::io::Error::from_raw_os_error(libc::EIO)),
        false => Ok(libc::XFS_SUPER_MAGIC),
    }
}

#[test]
fn the_path_rule_refuses_a_failed_type_read_of_the_descriptor_it_opened() {
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let meta = fs::metadata(&setup.state).unwrap();
    let judged = |fails: bool| {
        OWN.set(Some(((meta.dev(), meta.ino()), fails, 0)));
        super::binder::OPENED.set(Some(Box::new(|_: &Path| WALKED.set(true))));
        let reader = StandInType::set(own_reads);
        let judged = super::authority_directory(&setup.state);
        drop(reader);
        super::binder::OPENED.set(None);
        let seen = OWN.take().map(|(_, _, seen)| seen);
        (judged, seen)
    };
    assert_eq!(
        [judged(false), judged(true)],
        [
            (Ok(owner), Some(1)),
            (Err(AdmissionError::StateDirectory), Some(1))
        ],
        "(the path rule, the type reads of the state directory outside the walk) with every read answered \
         XFS, then with that read failed"
    );
}

thread_local! {
    static HELD_TMPFS: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

fn held_tmpfs_reads(file: std::os::fd::BorrowedFd<'_>) -> std::io::Result<super::local_fs::Magic> {
    use std::os::fd::AsRawFd;
    match HELD_TMPFS.get() == Some(file.as_raw_fd()) {
        true => Ok(libc::TMPFS_MAGIC),
        false => Ok(libc::XFS_SUPER_MAGIC),
    }
}

#[test]
fn the_held_check_refuses_a_tmpfs_type_its_own_descriptor_reads_behind_a_path_that_reads_xfs() {
    let setup = Setup::new();
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let held = setup
        .lock
        .directory()
        .anchored()
        .file_name()
        .and_then(|number| number.to_str()?.parse::<i32>().ok())
        .expect("premise: the held directory's descriptor number");
    HELD_TMPFS.set(Some(held));
    let reader = StandInType::set(held_tmpfs_reads);
    let checked = (
        super::authority_directory(&setup.state),
        setup.lock.check_authority_directory(),
    );
    drop(reader);
    HELD_TMPFS.set(None);
    assert_eq!(
        checked,
        (Ok(owner), Err(AdmissionError::StateDirectory)),
        "(the path's rule, the held directory's check) with the lock's descriptor alone read as tmpfs"
    );
}

#[test]
fn an_unread_overflow_user_id_refuses_ahead_of_the_type_rule_in_both_checks() {
    use super::fixture::StandInOverflow;
    let setup = Setup::new();
    let judged = |overflow: StandInOverflow| {
        let typed = Typed::new(&setup.state, Ok(libc::TMPFS_MAGIC));
        let judged = (
            super::authority_directory(&setup.state),
            setup.lock.check_authority_directory(),
        );
        drop(typed);
        drop(overflow);
        judged
    };
    let unread = judged(StandInOverflow::reading(&setup.root.join("absent")));
    let read = judged(StandInOverflow::holding(
        &setup.root,
        &format!("{}\n", u32::MAX),
    ));
    let overflow = Err(AdmissionError::OverflowUser);
    let directory = Err(AdmissionError::StateDirectory);
    assert_eq!(
        [unread, read],
        [(overflow, overflow), (directory, directory)],
        "(authority_directory, check_authority_directory) of a state directory read as tmpfs with an absent \
         overflow user ID file, then with an ID no file carries"
    );
}

/// The directory check walks the path its lock was given by, links as written. A lock given through a link
/// that stands in a directory its group and others can write is refused: another user can re-point that link,
/// so the path leads where that user chooses. The same lock given through a link in a private directory is
/// admitted.
#[test]
fn a_lock_given_through_a_shared_link_is_refused() {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let mut setup = Setup::new();
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let linked = |name: &str, mode: u32| {
        let above = setup.state.with_extension(name);
        fs::DirBuilder::new().mode(0o700).create(&above).unwrap();
        let link = above.join("state");
        symlink(&setup.state, &link).unwrap();
        fs::set_permissions(&above, fs::Permissions::from_mode(mode)).unwrap();
        (above, link)
    };
    let places = [linked("private", 0o700), linked("shared", 0o777)];
    let mut checked = Vec::new();
    for (_, link) in &places {
        setup.lock = super::fixture::acquired_once_free(&setup.root).unwrap();
        setup.lock = super::fixture::acquired_once_free(link).unwrap();
        checked.push(setup.lock.check_authority_directory());
    }
    setup.relock();
    for (above, link) in &places {
        fs::remove_file(link).unwrap();
        fs::remove_dir(above).unwrap();
    }
    assert_eq!(
        checked,
        [Ok(owner), Err(AdmissionError::StateDirectory)],
        "the check of a lock given through a link in a private directory, then through a link in a \
         directory its group and others can write"
    );
}

/// A lock given through its owner's own link, in a private directory. `led` re-points that link and runs the
/// check.
struct Linked {
    setup: Setup,
    above: PathBuf,
    link: PathBuf,
}

impl Linked {
    fn new() -> Self {
        use std::os::unix::fs::{DirBuilderExt, symlink};
        let mut setup = Setup::new();
        let above = setup.state.with_extension("linked");
        fs::DirBuilder::new().mode(0o700).create(&above).unwrap();
        let link = above.join("state");
        symlink(&setup.state, &link).unwrap();
        setup.lock = super::fixture::acquired_once_free(&setup.root).unwrap();
        setup.lock = super::fixture::acquired_once_free(&link).unwrap();
        Self { setup, above, link }
    }

    fn led(&self, to: &Path) -> Result<u32, AdmissionError> {
        fs::remove_file(&self.link).unwrap();
        std::os::unix::fs::symlink(to, &self.link).unwrap();
        self.setup.lock.check_authority_directory()
    }
}

impl Drop for Linked {
    fn drop(&mut self) {
        let link = fs::remove_file(&self.link);
        let above = fs::remove_dir(&self.above);
        if !std::thread::panicking() {
            link.and(above).unwrap();
        }
    }
}

/// The directory check holds the lock's saved canonical path to the directory the lock holds, whatever the path
/// the lock was given by leads to. The locked directory is moved aside and the owner's link, which the lock was
/// given by, is led to the moved directory, so the given path still ends at the lock's directory. With another
/// private directory at the saved path the check refuses; a check that held the given path's end alone would
/// admit it. With the owner's own link at the saved path, led to the moved directory, the saved path leads to
/// the lock's directory and its own entry is no directory, and the check refuses as well; a check that held
/// the end of the saved path's walk alone, which follows that link, would admit it.
#[test]
fn the_directory_check_holds_the_saved_path_where_the_given_path_still_leads_to_the_locked_directory()
 {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let linked = Linked::new();
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let locked = linked.setup.lock.directory().metadata().unwrap();
    let reaches_the_lock = |path: &Path| {
        let end = fs::metadata(path).unwrap();
        (end.dev(), end.ino()) == (locked.dev(), locked.ino())
    };
    let state = linked.setup.state.clone();
    let at_its_path = linked.led(&state);
    let aside = state.with_extension("aside");
    fs::rename(&state, &aside).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
    let another_directory = linked.led(&aside);
    let given_reaches = reaches_the_lock(&linked.link);
    fs::remove_dir(&state).unwrap();
    symlink(&aside, &state).unwrap();
    let a_link = linked.setup.lock.check_authority_directory();
    let saved_reaches = reaches_the_lock(&state);
    fs::remove_file(&state).unwrap();
    fs::rename(&aside, &state).unwrap();
    assert_eq!(
        (
            at_its_path,
            given_reaches,
            another_directory,
            saved_reaches,
            a_link
        ),
        (
            Ok(owner),
            true,
            Err(AdmissionError::StateDirectory),
            true,
            Err(AdmissionError::StateDirectory)
        ),
        "(the check with the locked directory at its saved path, the given path leads to the locked directory \
         behind the move, the check with another private directory at the saved path, the saved path leads \
         to the locked directory through the owner's link, the check with that link at the saved path)"
    );
}

/// The directory check judges the path its lock was given by and does not hold where that path ends: the lock
/// holds its directory by descriptor, and the saved canonical path is what the check holds to it. With the
/// owner's own link led to another private directory behind the acquisition, the check admits the lock, whose
/// records go on in the directory it holds, and admits it as well once that directory is open to others for
/// reading: the given path's end is an entry of the walk and no state directory. With that directory opened to
/// others for writing, the given path ends at an entry another user can change, and the check refuses. With
/// the link's directory opened to others for writing, the given path is one another user can lead elsewhere,
/// and the check refuses. With the link taken away, the given path names no entry, and the check refuses.
/// A check that held the given path's end to the lock's directory would refuse the first; one that judged that
/// end as a state directory would refuse the second; one that walked the directory above the given path's
/// last name alone would admit the third; one that walked the saved path alone would admit the last three.
#[test]
fn the_directory_check_judges_the_given_path_and_does_not_hold_where_it_ends() {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let linked = Linked::new();
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let elsewhere = linked.setup.state.with_extension("elsewhere");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&elsewhere)
        .unwrap();
    let led_elsewhere = linked.led(&elsewhere);
    fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o755)).unwrap();
    let led_to_a_readable_directory = linked.setup.lock.check_authority_directory();
    fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o777)).unwrap();
    let led_to_a_shared_directory = linked.setup.lock.check_authority_directory();
    fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&linked.above, fs::Permissions::from_mode(0o777)).unwrap();
    let through_a_shared_directory = linked.setup.lock.check_authority_directory();
    fs::set_permissions(&linked.above, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_file(&linked.link).unwrap();
    let by_no_entry = linked.setup.lock.check_authority_directory();
    symlink(&elsewhere, &linked.link).unwrap();
    fs::remove_dir(&elsewhere).unwrap();
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        (
            led_elsewhere,
            led_to_a_readable_directory,
            led_to_a_shared_directory,
            through_a_shared_directory,
            by_no_entry
        ),
        (Ok(owner), Ok(owner), refused, refused, refused),
        "(the check with the owner's own link led to another private directory, the same with that \
         directory open to its group and others for reading, the same with it open to them for writing, \
         the same with the link's directory open to them for writing, the same with the link taken away)"
    );
}

/// No case can give a thread another user than its thread-group leader's, which takes a capability over a
/// second mapped user, so the rule is held in its source: the file reads the user it judges a state directory
/// by once, as the owner of `/proc/thread-self`, and no code of it names an entry of `/proc/self`.
#[test]
fn the_rule_reads_the_calling_thread_s_user() {
    const USER: &str = r#"fs::metadata("/proc/thread-self")"#;
    let reads = |source: &str| {
        let code = super::lock_directory_tests::code_of(source);
        (
            code.matches(USER).count(),
            code.matches("\"/proc/self").count(),
        )
    };
    let source = include_str!("authority.rs");
    assert_eq!(
        reads(source),
        (1, 0),
        "(reads of the calling thread's user, names of an entry of /proc/self) in the code of the rule's file"
    );
    let leader_s = source.replace(USER, r#"fs::metadata("/proc/self")"#);
    assert_eq!(
        reads(&leader_s),
        (0, 1),
        "the control: the same source with the thread-group leader's entry put back"
    );
}

/// The one spelling the directory check does not walk as given is the entry of a descriptor of the calling
/// thread, `/proc/thread-self/fd/<n>`, byte for byte: for it the check walks the lock's saved canonical path.
/// Each neighbor of that form is walked as given and refused, since it names an entry of the process file
/// system, though the first five of them lead to the locked directory. A form told by its path's components
/// would take the spelling with a `/` behind the number as the entry itself. A form told by digits alone would
/// take a number with a leading zero and one past the greatest a descriptor takes, neither of which
/// `HeldDirectory::anchored` writes or the process file system leads anywhere, and a form that took an empty
/// number would take the directory of the entries itself. The lock keeps the absolute form
/// of the path it was given, which holds no `.` and no doubled `/` but a leading pair; that pair is no part of
/// the form, and the check walks it as given.
#[test]
fn the_directory_check_takes_a_descriptor_s_own_entry_alone_as_no_path_to_walk() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::DirBuilderExt;
    let mut setup = Setup::new();
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let below = setup.state.join("below");
    fs::DirBuilder::new().mode(0o700).create(&below).unwrap();
    let open = |dir: &Path| fs::File::open(dir).unwrap();
    let (held, above, inner) = (
        open(&setup.state),
        open(setup.state.parent().unwrap()),
        open(&below),
    );
    let (held, above, inner) = (held.as_raw_fd(), above.as_raw_fd(), inner.as_raw_fd());
    let name = setup.state.file_name().unwrap().to_str().unwrap();
    let spellings = [
        format!("/proc/thread-self/fd/{held}"),
        format!("/proc/self/fd/{held}"),
        format!("/proc/{}/fd/{held}", std::process::id()),
        format!("/proc/thread-self/fd/{above}/{name}"),
        format!("/proc/thread-self/fd/{inner}/.."),
        format!("/proc/thread-self/fd/{held}/"),
        format!("/proc/thread-self/fd/{held}x"),
        "/proc/thread-self/fd".to_owned(),
        format!("/proc/thread-self/fd/0{held}"),
        format!("/proc/thread-self/fd/{}", i64::from(i32::MAX) + 1),
        "/proc/thread-self/fd/".to_owned(),
    ];
    let reaches = |spelling: &String| {
        let reached = fs::metadata(spelling).map(|entry| (entry.dev(), entry.ino()));
        let state = fs::metadata(&setup.state).map(|entry| (entry.dev(), entry.ino()));
        reached.ok() == state.ok()
    };
    assert_eq!(
        spellings.each_ref().map(reaches),
        [
            true, true, true, true, true, true, false, false, false, false, false
        ],
        "the premise: each of the first six spellings leads to the locked directory, and no later one"
    );
    let freed = super::fixture::acquired_once_free(&setup.root).unwrap();
    let mut lock = std::mem::replace(&mut setup.lock, freed);
    let mut checked = Vec::new();
    for spelling in &spellings {
        lock = lock.reached_by(Path::new(spelling)).unwrap();
        checked.push(lock.check_authority_directory());
    }
    setup.lock = lock.reached_by(&setup.state).unwrap();
    fs::remove_dir(&below).unwrap();
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        checked,
        [
            Ok(owner),
            refused,
            refused,
            refused,
            refused,
            refused,
            refused,
            refused,
            refused,
            refused,
            refused
        ],
        "the check of a lock given by the entry of a descriptor of the calling thread, by the same entry \
         under /proc/self and under the process's id, with a further name behind the number, with `..` \
         behind it, with a `/` behind it, with a letter in the number, with no number, with a zero ahead of \
         the number, with a number past the greatest a descriptor takes, and with a `/` and no number"
    );
}

/// A lock given by the entry of a descriptor of the calling thread is held to the directory its saved
/// canonical path leads to: with another private directory at that path, the walk ends at a directory the
/// lock does not hold, and the check refuses. A check that took such a lock's directory with no walk held to
/// it would admit the second reading.
#[test]
fn the_directory_check_holds_a_lock_given_by_a_descriptor_s_entry_to_the_directory_its_saved_path_leads_to()
 {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::DirBuilderExt;
    let mut setup = Setup::new();
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let held = fs::File::open(&setup.state).unwrap();
    let entry = format!("/proc/thread-self/fd/{}", held.as_raw_fd());
    let freed = super::fixture::acquired_once_free(&setup.root).unwrap();
    let lock = std::mem::replace(&mut setup.lock, freed);
    let lock = lock.reached_by(Path::new(&entry)).unwrap();
    let at_its_path = lock.check_authority_directory();
    let aside = setup.state.with_extension("aside");
    fs::rename(&setup.state, &aside).unwrap();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&setup.state)
        .unwrap();
    let led_elsewhere = lock.check_authority_directory();
    fs::remove_dir(&setup.state).unwrap();
    fs::rename(&aside, &setup.state).unwrap();
    setup.lock = lock.reached_by(&setup.state).unwrap();
    assert_eq!(
        (at_its_path, led_elsewhere),
        (Ok(owner), Err(AdmissionError::StateDirectory)),
        "(the check with the locked directory at its saved path, the check with another private directory \
         there)"
    );
}

/// The path rule judges the directory its walk ends at: it reads owner, mode and type on the descriptor the
/// walk holds, and the entry the path names behind the walk must be that directory. The state directory stands
/// below a directory its group and others can write. An act at the walk's open of the directory above that one
/// moves it aside and puts a private directory with a private `state` at its path, and an act at the walk's
/// open of that `state` puts the first back. A rule that judged the path's entry by name ahead of its walk and
/// opened the path again behind it finds one directory at both readings and admits it, below a parent its
/// walk never read. With no act the rule refuses the writable parent, and with that parent private it admits
/// the directory. The walk alone, under the same script, admits its chain and ends at the stand-in, and opens
/// nothing behind the second act: so the refusal is the rule's comparison and no refusal of the walk.
#[test]
fn the_path_rule_refuses_a_directory_put_back_at_its_path_behind_a_walk_that_read_a_stand_in() {
    use std::cell::Cell;
    use std::os::unix::fs::DirBuilderExt;
    use std::rc::Rc;
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let base = crate::scratch::own_dir(&states(owner), "put-back", 0o700);
    let base = fs::canonicalize(base).unwrap();
    let (shared, aside, private) = (base.join("at"), base.join("aside"), base.join("private"));
    let (state, stand_in) = (shared.join("state"), private.join("state"));
    for directory in [&state, &stand_in] {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(directory)
            .unwrap();
    }
    let place = |entry: fs::Metadata| (entry.dev(), entry.ino());
    let stood_in = place(fs::metadata(&stand_in).unwrap());
    let alone = super::authority_directory(&state);
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let below_a_shared_parent = super::authority_directory(&state);
    // Counts 1 at the swap, 2 at the put-back, and 3 where the walk opens an entry behind the put-back.
    let script = || {
        let acts = Rc::new(Cell::new(0_usize));
        let (ran, above, last) = (Rc::clone(&acts), base.clone(), state.clone());
        let (from, held, to) = (shared.clone(), aside.clone(), private.clone());
        super::binder::OPENED.set(Some(Box::new(move |opened: &Path| {
            if opened == above && ran.get() == 0 {
                fs::rename(&from, &held).unwrap();
                fs::rename(&to, &from).unwrap();
                ran.set(1);
            } else if opened == last && ran.get() == 1 {
                fs::rename(&from, &to).unwrap();
                fs::rename(&held, &from).unwrap();
                ran.set(2);
            } else if ran.get() == 2 {
                ran.set(3);
            }
        })));
        acts
    };
    let walk_acts = script();
    let walked = super::binder::Trusted::read(owner).unwrap().judged(&state);
    super::binder::OPENED.set(None);
    let walked = walked
        .map(|(path, held)| (path, place(held.metadata().unwrap())))
        .map_err(|refused| (refused.path, refused.fault));
    let rule_acts = script();
    let behind_a_stand_in = super::authority_directory(&state);
    super::binder::OPENED.set(None);
    let back = fs::metadata(&shared)
        .map(|parent| parent.mode() & 0o777)
        .ok();
    fs::remove_dir_all(&base).unwrap();
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        (alone, below_a_shared_parent, back),
        (Ok(owner), refused, Some(0o777)),
        "the premise: (the rule over the directory below a private parent, the same below a parent others \
         can write, the mode of the parent at the path behind both scripts)"
    );
    assert_eq!(
        (walked, walk_acts.get(), rule_acts.get()),
        (Ok((state, stood_in)), 2, 2),
        "the premise: (the walk alone under the script: its path and the directory it ends at, the acts \
         that ran in it, the acts that ran in the rule's walk)"
    );
    assert_eq!(
        behind_a_stand_in, refused,
        "the rule over the directory below a parent others can write, with a private stand-in at that \
         parent's path while the walk read it"
    );
}

/// The rule judges owner and mode on the descriptor its walk holds and reads neither by the path's name. An
/// act at the walk's open of the state directory moves that directory aside and puts another of the same user
/// at its path. Where the walk opened a directory of mode 0700 and one of mode 0755 stands at the path behind
/// it, the rule admits, and the directory it returns is the one the walk opened. Where the walk opened one of
/// mode 0750, which the walk admits as an entry, and one of mode 0700 stands at the path behind it, the rule
/// refuses. A rule that read the mode by the path's name behind its walk would refuse the first and admit the
/// second. The case calls `admitted_directory` and not the path rule over it: that rule's comparison of the
/// path's own entry with the walk's directory refuses both readings, wherever the mode was read.
#[test]
fn the_rule_judges_owner_and_mode_on_the_directory_its_walk_opened() {
    use std::os::unix::fs::DirBuilderExt;
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let base = crate::scratch::own_dir(&states(owner), "judged-on-the-walk", 0o700);
    let base = fs::canonicalize(base).unwrap();
    let (state, other, aside) = (base.join("state"), base.join("other"), base.join("aside"));
    let place = |entry: fs::Metadata| (entry.dev(), entry.ino());
    let judged = |walked: u32, named: u32| {
        for (directory, mode) in [(&state, walked), (&other, named)] {
            fs::DirBuilder::new().mode(0o700).create(directory).unwrap();
            fs::set_permissions(directory, fs::Permissions::from_mode(mode)).unwrap();
        }
        let opened = place(fs::metadata(&state).unwrap());
        let (at, from, to, put) = (state.clone(), state.clone(), aside.clone(), other.clone());
        let mut act = Some(move || {
            fs::rename(&from, &to).unwrap();
            fs::rename(&put, &from).unwrap();
        });
        super::binder::OPENED.set(Some(Box::new(move |entry: &Path| {
            if entry == at {
                act.take().into_iter().for_each(|act| act());
            }
        })));
        let admitted = super::authority::admitted_directory(&state);
        super::binder::OPENED.set(None);
        let admitted =
            admitted.map(|(owner, held)| (owner, place(held.metadata().unwrap()) == opened));
        let at_the_path = fs::metadata(&state).map(|entry| entry.mode() & 0o777).ok();
        let moved = fs::metadata(&aside)
            .map(|entry| place(entry) == opened)
            .ok();
        for directory in [&state, &aside] {
            fs::remove_dir(directory).unwrap();
        }
        (admitted, at_the_path, moved)
    };
    let (private_walked, shared_named, first_moved) = judged(0o700, 0o755);
    let (shared_walked, private_named, second_moved) = judged(0o750, 0o700);
    fs::remove_dir(&base).unwrap();
    assert_eq!(
        (shared_named, first_moved, private_named, second_moved),
        (Some(0o755), Some(true), Some(0o700), Some(true)),
        "the premise: (the mode of the directory at the path behind the first walk, the directory that walk \
         opened stands aside, the same two behind the second walk)"
    );
    assert_eq!(
        (private_walked, shared_walked),
        (Ok((owner, true)), Err(AdmissionError::StateDirectory)),
        "(the rule where its walk opened a directory of mode 0700 and one of mode 0755 stands at the path \
         behind it, with whether it returns the directory the walk opened; the rule where its walk opened \
         one of mode 0750 and one of mode 0700 stands at the path behind it)"
    );
}

/// Behind its walk the directory check reads the saved path's own entry and holds it to the directory the lock
/// holds by device and inode, for a lock whose given path is its saved path as for every other. The lock is
/// taken by its canonical path, so the check walks one path. An act behind the walk and ahead of that reading
/// moves the locked directory aside and puts another entry at the saved path: once a link to the moved
/// directory, once another private directory of the same user. The walk ended at the locked directory, so the
/// comparison of its descriptor with the lock's holds in both, and the check refuses each by the saved path's
/// own entry. A check that read that entry only where the given path is another path would admit both, and
/// one that read it to refuse a link alone would admit the second.
#[test]
fn the_directory_check_holds_the_saved_path_s_own_entry_to_the_locked_directory_by_identity() {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let mut setup = Setup::new();
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let canonical = fs::canonicalize(&setup.state).unwrap();
    setup.lock = super::fixture::acquired_once_free(&setup.root).unwrap();
    setup.lock = super::fixture::acquired_once_free(&canonical).unwrap();
    let by_its_saved_path = setup.lock.named() == setup.lock.state_dir();
    let at_its_path = setup.lock.check_authority_directory();
    let aside = canonical.with_extension("aside");
    let locked = setup.lock.directory().metadata().unwrap();
    let place = |entry: &fs::Metadata| (entry.dev(), entry.ino());
    let behind_the_walk = |a_link: bool| {
        let ran = std::rc::Rc::new(std::cell::Cell::new(0_usize));
        let (acted, from, to) = (std::rc::Rc::clone(&ran), canonical.clone(), aside.clone());
        let behind = super::replay_control::ahead_of("directoryIdentity", move || {
            fs::rename(&from, &to).unwrap();
            match a_link {
                true => symlink(&to, &from).unwrap(),
                false => fs::DirBuilder::new().mode(0o700).create(&from).unwrap(),
            }
            acted.set(acted.get() + 1);
        });
        let checked = setup.lock.check_authority_directory();
        drop(behind);
        let entry = fs::symlink_metadata(&canonical).unwrap();
        let leads_to_the_lock =
            fs::metadata(&canonical).is_ok_and(|end| place(&end) == place(&locked));
        let stands = (entry.is_symlink(), entry.is_dir(), leads_to_the_lock);
        match a_link {
            true => fs::remove_file(&canonical).unwrap(),
            false => fs::remove_dir(&canonical).unwrap(),
        }
        fs::rename(&aside, &canonical).unwrap();
        (checked, ran.get(), stands)
    };
    let (linked, link_acts, a_link) = behind_the_walk(true);
    let (replaced, directory_acts, another_directory) = behind_the_walk(false);
    assert_eq!(
        (by_its_saved_path, at_its_path),
        (true, Ok(owner)),
        "the premise: (the lock's given path is its saved path, the check with the locked directory at \
         that path)"
    );
    assert_eq!(
        (link_acts, a_link, directory_acts, another_directory),
        (1, (true, false, true), 1, (false, true, false)),
        "the premise, with a link and then with another directory: (the runs of the act behind the walk, \
         the entry at the saved path behind it: a link, a directory, whether it leads to the locked \
         directory)"
    );
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        (linked, replaced),
        (refused, refused),
        "(the check with a link to the locked directory put at the saved path behind its walk, the check \
         with another private directory put there)"
    );
}

/// The directory check holds the owner and mode that the lock's own descriptor reported when the check began
/// to the rule, beside those of the directory its walk opened. The locked directory has mode 0750 when the
/// check reads the lock's descriptor, and an act ahead of the walk sets it to 0700. The walk opens a private
/// directory, which is the lock's by device and inode, and the check refuses by the reading of the lock's own
/// descriptor. A check that judged owner and mode on the walk's descriptor alone would admit. With the
/// directory private throughout, the check admits.
#[test]
fn the_directory_check_judges_the_mode_that_the_lock_s_own_descriptor_reported() {
    let setup = Setup::new();
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let private_throughout = setup.lock.check_authority_directory();
    fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o750)).unwrap();
    let ran = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let (acted, state) = (std::rc::Rc::clone(&ran), setup.state.clone());
    let ahead = super::replay_control::ahead_of("directoryWalk", move || {
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        acted.set(acted.get() + 1);
    });
    let checked = setup.lock.check_authority_directory();
    drop(ahead);
    let behind = fs::metadata(&setup.state).unwrap().mode() & 0o777;
    fs::set_permissions(&setup.state, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        (private_throughout, ran.get(), behind),
        (Ok(owner), 1, 0o700),
        "the premise: (the check of the private locked directory, the runs of the act ahead of the walk, \
         the directory's mode behind the act)"
    );
    assert_eq!(
        checked,
        Err(AdmissionError::StateDirectory),
        "the check of a locked directory whose mode was 0750 when the check read the lock's descriptor \
         and 0700 by its walk"
    );
}

/// One reading of the calling thread's user judges a whole directory check: the walk of the path the lock was
/// given by, the walk of its saved path, and both readings of an owner. The lock is given through the owner's
/// link, so the check walks two paths, and it reads the user once. A check whose walks each read the user for
/// themselves would read it twice, and its admission would not say that one user admitted every entry. The
/// path rule over the same directory reads it once as well. The count is of the calls of the file's one reader
/// of the user on this thread.
#[test]
fn the_directory_check_judges_both_its_walks_by_one_reading_of_the_thread_s_user() {
    let linked = Linked::new();
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let lock = &linked.setup.lock;
    let by_another_path = lock.named() != lock.state_dir();
    let counted = |judge: &dyn Fn() -> Result<u32, AdmissionError>| {
        let before = super::authority::CALLER_READS.get();
        let judged = judge();
        (judged, super::authority::CALLER_READS.get() - before)
    };
    let checked = counted(&|| lock.check_authority_directory());
    let ruled = counted(&|| super::authority_directory(&linked.setup.state));
    assert!(
        by_another_path,
        "the premise: the lock's given path is another than its saved path, so the check walks both"
    );
    assert_eq!(
        (checked, ruled),
        ((Ok(owner), 1), (Ok(owner), 1)),
        "(the directory check of a lock given through its owner's link, the path rule over its directory), \
         each with the readings of the calling thread's user it made"
    );
}

/// The path rule refuses an entry that is no directory though it meets the rule's owner and mode. The walk ends
/// at a regular file as at any entry that is no link, and the rule takes the walk's descriptor as a held
/// directory alone. A rule that took that descriptor with no reading of its kind would admit a private file
/// of the caller's as a state directory.
#[test]
fn the_path_rule_refuses_a_private_file_of_the_caller_s_at_the_state_path() {
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let base = crate::scratch::own_dir(&states(owner), "file-at-the-path", 0o700);
    let base = fs::canonicalize(base).unwrap();
    let file = base.join("state");
    fs::write(&file, b"").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    let walked = super::binder::Trusted::read(owner).unwrap().judged(&file);
    let walked = walked
        .map(|(path, end)| (path, end.metadata().unwrap().is_file()))
        .map_err(|refused| (refused.path, refused.fault));
    let admitted = super::authority::admitted_directory(&file).map(|(owner, _)| owner);
    let ruled = super::authority_directory(&file);
    fs::remove_file(&file).unwrap();
    fs::remove_dir(&base).unwrap();
    assert_eq!(
        walked,
        Ok((file, true)),
        "the premise: the walk admits the file's path and ends at the file"
    );
    let refused = Err(AdmissionError::StateDirectory);
    assert_eq!(
        (admitted, ruled),
        (refused, refused),
        "(admitted_directory, the path rule) of a file of the caller's with mode 0700"
    );
}
