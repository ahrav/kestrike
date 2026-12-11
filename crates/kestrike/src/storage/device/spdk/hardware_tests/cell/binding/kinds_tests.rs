use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::super::super::binding_tests::{BDF, EBS, on_driver, planted, rebooted, stated};
use super::super::super::commands::{Owner, Settle, owner_by, ruled_by, settle_by, stop_by};
use super::super::super::commands_tests::euid;
use super::super::super::inputs::{Inputs, Reader};
use super::super::super::measure::{
    Reads, Standing, Steps, Stopped, bind, concluded, custody_ended, device as probed, returned,
};
use super::super::super::measure_steps_tests::{freed, made_host};
use super::super::super::measure_tests::{
    clock, inputs, of_this_thread, on_two_low_cpus, provenance, variables,
};
use super::super::super::owner::{Refused, cpus_of};
use super::super::super::owner_tests::{Scratch, scripted};
use super::super::super::record::{Binding, Unjudged, ended};
use super::super::{
    Binder, HANDOFF, Host, Manifest, OwnerLock, Record, RecordStep, Recorded, held, mappings_path,
    moved, serial_admitted, spawn_quiet,
};
use super::{Local, OWNER_CASE, SERIAL, Stated, VOLUME, owned, stopping};
use crate::bind::{DeviceKind, DeviceRequest, NvmeBinding};
use crate::storage::CpuSet;

const INSTANCE_STORAGE: (&str, &str) = ("Amazon EC2 NVMe Instance Storage", "0xcd01");
const DIRECT_DISK: (&str, &str) = ("Amazon EC2 NVMe Instance Storage", "0xcd02");
const VOLUME_ID: &str = "vol-0123456789abcdef0";
const VOLUME_SERIAL: &str = "vol0123456789abcdef0";
const SPARE_SERIAL: &str = "AWS1F2E3D4C5B6A7981";
const OTHER_BDF: &str = "0000:00:1e.0";

const CACHE_NAME: &str = "vol-0a1b2c3d4e5f60718";
const LOCAL_SERIAL: &str = "AWS1F2E3D4C5B6A7980";
const DAMAGED_BOOTS: [&str; 4] = [
    "",
    "6f2a9a1c-0000-4000-8000-00000000000",
    "6f2a9a1c-0000-4000-8000-00000000000g",
    "6f2a9a1c0-000-4000-8000-000000000009",
];
const EARLIER_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000009";
const OTHER_INSTANCE: &str = "i-0123456789abcdef1";
const DAMAGED_INSTANCES: [&str; 2] = ["", "i-xyz"];

impl Record {
    fn local() -> Self {
        let mut record = Self::sample().of_kind(DeviceKind::Nvme);
        if let Some(nvme) = record.0.nvme.as_mut() {
            nvme.volume = CACHE_NAME.to_owned();
            nvme.serial = LOCAL_SERIAL.to_owned();
            nvme.pci = (0x1d0f, 0xcd01);
        }
        record
    }

    fn st1() -> Self {
        Self::sample().of_kind(DeviceKind::Hdd)
    }

    fn of_kind(&self, kind: DeviceKind) -> Self {
        let mut other = self.clone();
        if let Some(nvme) = other.0.nvme.as_mut() {
            nvme.kind = kind;
        }
        other
    }
}

fn var(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + use<> {
    let named: HashMap<String, String> = (pairs.iter())
        .map(|(short, value)| (Reader::name(short), (*value).to_owned()))
        .collect();
    move |name| named.get(name).map(std::ffi::OsString::from)
}

fn read_stated(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Stated, String> {
    Stated::read(var, &Host::system())
}

fn nvme() -> Stated {
    read_stated(&var(&[(VOLUME, CACHE_NAME), (SERIAL, LOCAL_SERIAL)])).unwrap()
}

fn hdd() -> Stated {
    read_stated(&var(&[(VOLUME, VOLUME_ID)])).unwrap()
}

struct Planted {
    _scratch: Scratch,
    state: PathBuf,
    host: Host,
}

impl Planted {
    fn new(record: &Record, serial: &str, identity: (&str, &str)) -> Self {
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        std::fs::create_dir(&state).unwrap();
        let private = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(&state, private).unwrap();
        let pair = record.pair();
        let host = made_host(scratch.path(), pair.0, pair.1);
        planted(&host, "nvme1", BDF, serial, identity);
        Self {
            _scratch: scratch,
            state,
            host,
        }
    }

    fn local(&self, stated: Stated) -> Local {
        let binder = Binder::new(self.host.clone(), self.state.clone());
        Local { binder, stated }
    }

    fn lock(&self) -> OwnerLock {
        let taken = || OwnerLock::acquire(&self.state).map_err(|_| "the owner lock".to_owned());
        freed(taken).unwrap()
    }

    fn record(&self) -> Option<Vec<u8>> {
        std::fs::read(mappings_path(&self.state)).ok()
    }

    fn driver(&self) -> Option<PathBuf> {
        let pci = self.host.sys().join("bus/pci/devices").join(BDF);
        std::fs::read_link(pci.join("driver")).ok()
    }

    fn inputs(&self, namespace: &str) -> Inputs {
        Inputs {
            device: Path::new("/dev").join(namespace),
            ..inputs(&self.state)
        }
    }
}

/// The probe uses the stated NVMe serial to identify the disk; the binding record stores the cache name and serial separately.
#[test]
fn an_nvme_entry_requests_its_stated_serial_under_a_cache_name_stated_apart_from_it() {
    let stated = nvme();
    assert_eq!(stated.kind, DeviceKind::Nvme);
    assert_eq!(stated.serial, LOCAL_SERIAL);
    let request = DeviceRequest::stated(Some(DeviceKind::Nvme), CACHE_NAME, Some(LOCAL_SERIAL));
    assert_eq!(stated.request(), request);
    let refused = |pairs: &[(&str, &str)]| read_stated(&var(pairs)).unwrap_err();
    let volume = Reader::name(VOLUME);
    assert!(refused(&[(VOLUME, LOCAL_SERIAL), (SERIAL, LOCAL_SERIAL)]).starts_with(&volume));
    assert!(
        refused(&[
            (VOLUME, VOLUME_ID.to_uppercase().as_str()),
            (SERIAL, LOCAL_SERIAL)
        ])
        .starts_with(&volume)
    );
    let unset = format!("{volume}: the cache's name under nvme or the volume ID under hdd");
    assert_eq!(refused(&[(SERIAL, LOCAL_SERIAL)]), unset);
    assert_eq!(refused(&[]), unset);
    let cache =
        format!("{volume}: the cache's name, vol- and 1 to 17 lowercase hexadecimal digits");
    for given in ["vol-0A1B2C3D4E5F60718", "vol-0a1b2c3d4e5f607180"] {
        assert!(crate::bind::serial_of(given).is_some(), "{given}");
        let named = refused(&[(VOLUME, given), (SERIAL, LOCAL_SERIAL)]);
        assert_eq!(named, cache, "{given}");
    }
    for serial in ["AWS 1", "AWS=1", "", "AWS1F2E3D4C5B6A798012"] {
        let named = refused(&[(VOLUME, CACHE_NAME), (SERIAL, serial)]);
        assert!(
            named.starts_with(&Reader::name(SERIAL)),
            "{serial:?}: {named}"
        );
    }

    let record = Record::local();
    let cell = Planted::new(&record, LOCAL_SERIAL, INSTANCE_STORAGE);
    let local = cell.local(stated);
    let found = local.resolved(LOCAL_SERIAL).unwrap();
    assert_eq!((found.bdf(), found.namespace()), (BDF, "nvme1n1"));
    assert_eq!(
        (found.0.kind, found.0.pci),
        (DeviceKind::Nvme, (0x1d0f, 0xcd01))
    );
    let named = crate::bind::serial_of(CACHE_NAME).unwrap();
    let unstated = format!("the serial {named:?} is not the stated one");
    assert_eq!(local.resolved(&named), Err(unstated));
    assert_eq!(cell.host.resolved(&named), Err("NotFound".to_owned()));
    assert_eq!(cell.host.resolved(LOCAL_SERIAL), Err("VolumeId".to_owned()));
    let bare = read_stated(&var(&[(VOLUME, named.as_str()), (SERIAL, LOCAL_SERIAL)])).unwrap();
    assert_eq!(bare.volume, CACHE_NAME);
    let request = DeviceRequest::stated(Some(DeviceKind::Nvme), &named, Some(LOCAL_SERIAL));
    assert_eq!(bare.request(), request);
    let lock = cell.lock();
    let device = probed(&cell.inputs("nvme1n1").base(), &local, &lock).unwrap();
    assert_eq!(
        (device.step, device.serial.as_str()),
        (Binding::Bind, LOCAL_SERIAL)
    );
    assert_eq!(device.resolved.as_ref(), Some(&found));

    record.write(&cell.state);
    let (bound, current) = local.held(&lock, record.pair()).unwrap().unwrap();
    assert!(current);
    assert_eq!(
        (bound.0.volume.as_str(), bound.serial()),
        (CACHE_NAME, LOCAL_SERIAL)
    );
    assert_eq!(
        local.admitted(&lock, record.pair(), LOCAL_SERIAL, Some(&bound)),
        Ok(bound)
    );
    let bare = cell.local(bare);
    let current = bare.held(&lock, record.pair());
    assert!(matches!(current, Ok(Some((_, true)))), "{current:?}");
    let passed = [
        (Reader::name(VOLUME), named),
        (Reader::name(SERIAL), LOCAL_SERIAL.to_owned()),
    ];
    assert_eq!(bare.passed(), passed);
}

/// The `hdd` and `ebs` entries share PCI pair `1d0f:8061`, so each requires a binding record of the matching kind.
#[test]
fn an_st1_volume_is_requested_by_its_volume_id_and_told_from_an_ebs_volume_by_the_recorded_kind() {
    let _quiet = spawn_quiet();
    let stated = hdd();
    assert_eq!(
        (stated.kind, stated.serial.as_str()),
        (DeviceKind::Hdd, VOLUME_SERIAL)
    );
    let request = DeviceRequest::stated(Some(DeviceKind::Hdd), VOLUME_ID, None);
    assert_eq!(stated.request(), request);
    let unnamed = read_stated(&var(&[(VOLUME, "st1")])).unwrap_err();
    assert!(unnamed.starts_with(&Reader::name(VOLUME)), "{unnamed}");

    let record = Record::st1();
    let cell = Planted::new(&record, VOLUME_SERIAL, EBS);
    let local = cell.local(stated);
    let st1 = local.resolved(VOLUME_SERIAL).unwrap();
    let ebs = cell.host.resolved(VOLUME_SERIAL).unwrap();
    assert_eq!((st1.bdf(), st1.0.pci), (ebs.bdf(), ebs.0.pci));
    assert_eq!(st1.0.pci, (0x1d0f, 0x8061));
    assert_eq!((st1.0.kind, ebs.0.kind), (DeviceKind::Hdd, DeviceKind::Ebs));

    let lock = cell.lock();
    record.write(&cell.state);
    let (bound, current) = local.held(&lock, record.pair()).unwrap().unwrap();
    assert!(current);
    let parts = (bound.0.kind, bound.serial(), bound.0.pci);
    assert_eq!(parts, (DeviceKind::Hdd, VOLUME_SERIAL, (0x1d0f, 0x8061)));
    let unkind = held(&lock, record.pair()).unwrap_err();
    assert_eq!(unkind, "the mappings file records a device of another kind");
    let ebs_record = Record::sample();
    ebs_record.write(&cell.state);
    let before = cell.record();
    let refused = local.held(&lock, record.pair()).unwrap_err();
    assert_eq!(refused, "the mappings file records another kind");
    let admitted = local.admitted(&lock, record.pair(), VOLUME_SERIAL, None);
    assert_eq!(admitted, Err(Refused::new("mappings")));
    let probe = probed(&cell.inputs("nvme1n1").base(), &local, &lock);
    assert_eq!(probe, Err(refused));
    drop(lock);
    let attribute = on_driver(&cell.host, BDF, "vfio-pci");
    let stood = (cell.driver(), std::fs::read(&attribute).unwrap());
    let released = freed(|| local.release(VOLUME_SERIAL, None));
    assert_eq!(
        released,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!(cell.record(), before);
    assert_eq!((cell.driver(), std::fs::read(&attribute).unwrap()), stood);

    let bare = read_stated(&var(&[(VOLUME, VOLUME_SERIAL)])).unwrap();
    assert_eq!(
        (bare.volume.as_str(), bare.serial.as_str()),
        (VOLUME_ID, VOLUME_SERIAL)
    );
    let request = DeviceRequest::stated(Some(DeviceKind::Hdd), VOLUME_SERIAL, None);
    assert_eq!(bare.request(), request);
    let bare = cell.local(bare);
    record.write(&cell.state);
    let lock = cell.lock();
    let current = bare.held(&lock, record.pair());
    assert!(matches!(current, Ok(Some((_, true)))), "{current:?}");
    let passed = [(Reader::name(VOLUME), VOLUME_SERIAL.to_owned())];
    assert_eq!(bare.passed(), passed);
}

fn changed(record: &Record, change: impl Fn(&mut NvmeBinding)) -> Record {
    let mut other = record.clone();
    change(other.0.nvme.as_mut().unwrap());
    other
}

/// A mismatch in serial, volume ID, PCI pair, original driver, or device kind blocks reuse, admission, and release and preserves the mappings file byte for byte. Admission, release, and read-back also require a supplied binding to match the recorded PCI address and namespace ID.
#[test]
fn a_changed_serial_address_namespace_boot_or_driver_reuses_and_restores_no_record() {
    let _quiet = spawn_quiet();
    let record = Record::local();
    let cell = Planted::new(&record, LOCAL_SERIAL, INSTANCE_STORAGE);
    let local = cell.local(nvme());
    let (pair, base) = (record.pair(), cell.inputs("nvme1n1").base());
    let attribute = on_driver(&cell.host, BDF, "vfio-pci");
    let unmoved = || {
        (
            cell.record(),
            cell.driver(),
            std::fs::read(&attribute).unwrap(),
        )
    };
    let foreign = changed(&record, |_| ());
    let foreign = Record(crate::bind::Mappings {
        instance: "i-0123456789abcdef1".to_owned(),
        ..foreign.0
    });
    let others = [
        (
            changed(&record, |nvme| nvme.serial = SPARE_SERIAL.to_owned()),
            "the mappings file records another serial",
        ),
        (
            changed(&record, |nvme| {
                nvme.volume = "vol-0a1b2c3d4e5f60719".to_owned()
            }),
            "the mappings file records another cache name or volume ID",
        ),
        (
            changed(&record, |nvme| nvme.pci = (0x1d0f, 0xcd02)),
            "the mappings file records another PCI pair",
        ),
        (
            changed(&record, |nvme| {
                nvme.original_driver = "uio_pci_generic".to_owned()
            }),
            "the mappings file records another original driver",
        ),
        (
            record.of_kind(DeviceKind::Hdd),
            "the mappings file records another kind",
        ),
        (record.with_eni(), "the mappings file records an ENI"),
        (foreign, "the mappings file: Instance"),
    ];
    for (other, why) in others {
        other.write(&cell.state);
        let before = unmoved();
        let lock = cell.lock();
        assert_eq!(local.held(&lock, pair), Err(why.to_owned()));
        assert_eq!(probed(&base, &local, &lock), Err(why.to_owned()));
        let admitted = local.admitted(&lock, pair, LOCAL_SERIAL, None);
        assert_eq!(admitted, Err(Refused::new("mappings")), "{why}");
        drop(lock);
        let released = freed(|| local.release(LOCAL_SERIAL, None));
        assert_eq!(
            released,
            Err("release: the mappings file: mappings".to_owned())
        );
        assert_eq!(unmoved(), before, "{why}");
    }
    let unnamed = (local.stated).standing(&record.without_volume().0, Ok(()));
    assert_eq!(
        unnamed,
        Err("the mappings file records no volume".to_owned())
    );
    record.write_in_the_other_format(&cell.state);
    let before = unmoved();
    let lock = cell.lock();
    let unread = "the mappings file: Version".to_owned();
    assert_eq!(local.held(&lock, pair), Err(unread.clone()));
    assert_eq!(probed(&base, &local, &lock), Err(unread));
    let admitted = local.admitted(&lock, pair, LOCAL_SERIAL, None);
    assert_eq!(admitted, Err(Refused::new("mappings")));
    drop(lock);
    let released = freed(|| local.release(LOCAL_SERIAL, None));
    assert_eq!(
        released,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!(unmoved(), before);

    record.write(&cell.state);
    let before = unmoved();
    let lock = cell.lock();
    let (bound, _) = local.held(&lock, pair).unwrap().unwrap();
    let elsewhere = moved(&bound, OTHER_BDF);
    let mut renumbered = bound.clone();
    renumbered.0.nsid = 2;
    assert!(returned(&local, LOCAL_SERIAL, &bound).is_some());
    for whole in [&elsewhere, &renumbered] {
        let admitted = local.admitted(&lock, pair, LOCAL_SERIAL, Some(whole));
        assert_eq!(admitted, Err(Refused::new("mappings-volume")));
        assert_eq!(returned(&local, LOCAL_SERIAL, whole), None);
    }
    let unstated = local.admitted(&lock, pair, SPARE_SERIAL, None);
    assert_eq!(unstated, Err(Refused::new("mappings-volume")));
    drop(lock);
    let refused = "release: the mappings file: mappings-volume".to_owned();
    for whole in [&elsewhere, &renumbered] {
        let released = freed(|| local.release(LOCAL_SERIAL, Some(whole)));
        assert_eq!(released, Err(refused.clone()));
        let forward = Owner::release_under(&local, cell.lock(), LOCAL_SERIAL, Some(whole));
        assert_eq!(forward, Err(refused.clone()));
    }
    let released = freed(|| local.release(SPARE_SERIAL, None));
    assert_eq!(released, Err(refused.clone()));
    let forward = Owner::release_under(&local, cell.lock(), SPARE_SERIAL, None);
    assert_eq!(forward, Err(refused.clone()));
    assert_eq!(unmoved(), before);
    let replaced = changed(&record, |nvme| nvme.bdf = OTHER_BDF.to_owned());
    replaced.write(&cell.state);
    let before = unmoved();
    let lock = cell.lock();
    let standing = local.held(&lock, pair).unwrap().unwrap();
    assert_eq!((standing.0.bdf(), standing.1), (OTHER_BDF, true));
    drop(lock);
    let released = freed(|| local.release(LOCAL_SERIAL, Some(&bound)));
    assert_eq!(released, Err(refused));
    assert_eq!(unmoved(), before);

    let mut stale = record.clone();
    stale.0.boot = "6f2a9a1c-0000-4000-8000-000000000009".to_owned();
    stale.write(&cell.state);
    let before = unmoved();
    let lock = cell.lock();
    assert!(matches!(local.held(&lock, pair), Ok(Some((_, false)))));
    let device = probed(&base, &local, &lock).unwrap();
    assert_eq!(device.step, Binding::Refuse);
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let (why, standing) =
        bind(&device, &record.manifest(), &local, lock, limit, &base).unwrap_err();
    assert!(
        why.starts_with("the mappings file is of another boot"),
        "{why}"
    );
    assert_eq!(standing, Standing::Stale);
    let released = freed(|| local.release(LOCAL_SERIAL, None));
    assert_eq!(
        released,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!(unmoved(), before);
    let pci = cell.host.sys().join("bus/pci/devices").join(BDF);
    std::fs::remove_file(pci.join("driver")).unwrap();
    on_driver(&cell.host, BDF, "nvme");
    let lock = cell.lock();
    assert_eq!(
        probed(&base, &local, &lock).map(|device| device.step),
        Ok(Binding::RemoveThenBind)
    );
    let respun = changed(&stale, |nvme| nvme.serial = SPARE_SERIAL.to_owned());
    respun.write(&cell.state);
    let why = "the mappings file records another serial".to_owned();
    assert_eq!(probed(&base, &local, &lock), Err(why));
}

#[test]
fn a_bind_refused_ahead_of_the_driver_move_leaves_the_device_on_its_kernel_driver_with_no_record() {
    let _quiet = spawn_quiet();
    let record = Record::local();
    let mut cell = Planted::new(&record, LOCAL_SERIAL, INSTANCE_STORAGE);
    cell.host = Host(crate::bind::Host {
        dev: cell.host.0.root.join("dev"),
        ..cell.host.0.clone()
    });
    std::fs::create_dir_all(cell.host.dev()).unwrap();
    let attribute = on_driver(&cell.host, BDF, "nvme");
    let local = cell.local(nvme());
    let base = cell.inputs("nvme1n1").base();
    let unmoved = || {
        let attribute = std::fs::read_to_string(&attribute).unwrap();
        (cell.record(), cell.driver(), attribute)
    };
    let before = unmoved();
    assert_eq!((before.0.as_ref(), before.2.as_str()), (None, "(null)\n"));
    let bound = |manifest: &Manifest| {
        let lock = cell.lock();
        let device = probed(&base, &local, &lock).unwrap();
        assert_eq!(device.step, Binding::Bind);
        let mut now = clock();
        let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
        bind(&device, manifest, &local, lock, limit, &base)
    };
    let (why, standing) = bound(&record.manifest()).unwrap_err();
    assert!(why.starts_with("wc-manifest: "), "{why}");
    assert_eq!((standing, unmoved()), (Standing::None, before.clone()));
    let approved = record.approved_on(&cell.host).manifest();
    let (why, standing) = bound(&approved).unwrap_err();
    assert_eq!(why, "bind: identity: unverifiable what=dev");
    assert_eq!((standing, unmoved()), (Standing::None, before.clone()));
    let unbound = local.bind(LOCAL_SERIAL, &approved, false).unwrap_err();
    assert_eq!(unbound.why, "identity: unverifiable what=dev");
    assert!(!unbound.unrestored && !unbound.manifest, "{unbound:?}");
    let other = local.bind(SPARE_SERIAL, &approved, false).unwrap_err();
    assert_eq!(other.why, "the serial is not the stated one");
    assert_eq!(unmoved(), before);
    let st1 = cell.local(hdd());
    let requests = [
        (local.bind_request(&approved, true), nvme(), true),
        (st1.bind_request(&approved, false), hdd(), false),
    ];
    for (request, stated, allowed) in requests {
        assert_eq!(request.device, Some(stated.request()));
        assert!(request.eni.is_none() && request.others.is_empty());
        assert_eq!(request.posture.allow_no_iommu, allowed);
        assert_eq!(request.wc, &approved.wc);
    }
    let kinds = include_str!("kinds.rs");
    let bind = &kinds[kinds.find("\n    fn bind(").unwrap()..];
    let bind = &bind[..bind.find("\n    }\n").unwrap()];
    let made = "let request = self.bind_request(manifest, allow_no_iommu);";
    let sent = bind.find("self.bound_as(product.bind(&request))").unwrap();
    assert!(bind.find(made).unwrap() < sent);

    use crate::bind::BindError;
    let parts = |bound: Result<crate::bind::Mappings, BindError>| match local.bound_as(bound) {
        Ok(bound) => Ok(bound),
        Err(refused) => Err((refused.why, refused.unrestored, refused.manifest)),
    };
    let written = record.0.nvme.clone().map(Recorded);
    assert_eq!(parts(Ok(record.0.clone())), Ok(written));
    let devices = record.with_eni().without_volume();
    assert_eq!(parts(Ok(devices.0)), Ok(None));
    let others = [
        record.of_kind(DeviceKind::Hdd),
        changed(&record, |nvme| nvme.serial = SPARE_SERIAL.to_owned()),
        changed(&record, |nvme| nvme.pci = (0x1d0f, 0xcd02)),
    ];
    for other in others {
        let why =
            "the bound record is not of the stated parts; release: the mappings file: mappings";
        assert_eq!(parts(Ok(other.0)), Err((why.to_owned(), false, false)));
        assert_eq!(
            unmoved(),
            before,
            "no record stands, and the release moves nothing"
        );
    }
    let failed = || BindError::Unrestored(Box::new((BindError::Changed, BindError::Posture)));
    assert_eq!(
        parts(Err(failed())),
        Err((failed().to_string(), true, false))
    );
    let moved = Err((BindError::Changed.to_string(), false, false));
    assert_eq!(parts(Err(BindError::Changed)), moved);

    let ebs = Planted::new(&record, LOCAL_SERIAL, EBS);
    let attribute = on_driver(&ebs.host, BDF, "nvme");
    let stood = (ebs.driver(), std::fs::read(&attribute).unwrap());
    let local = ebs.local(nvme());
    let lock = ebs.lock();
    let kinded = probed(&ebs.inputs("nvme1n1").base(), &local, &lock).unwrap_err();
    assert!(kinded.starts_with("the controller: KindModel"), "{kinded}");
    assert_eq!(ebs.record(), None);
    assert_eq!((ebs.driver(), std::fs::read(&attribute).unwrap()), stood);
}

/// A bind whose record is of another stated part is refused, and the refusal releases the record the bind wrote
/// through that record's own parts: the mappings file is removed and the saved override is restored. The rows
/// vary the part that differs: the record's cache name, the command's kind, its serial and its PCI pair. A mappings
/// file that differs from the bind's record in a device field or in its manifest stays, and so does a record of
/// another original driver, each with the device as it stood.
#[test]
fn a_bind_whose_record_is_of_another_stated_part_releases_the_whole_record_it_wrote() {
    let _quiet = spawn_quiet();
    let refused = "the bound record is not of the stated parts";
    let renamed = |record: &Record| {
        changed(record, |nvme| {
            nvme.volume = "vol-0123456789abcdef1".to_owned()
        })
    };
    let own = |record: &Record| record.clone();
    let spare = || read_stated(&var(&[(VOLUME, CACHE_NAME), (SERIAL, SPARE_SERIAL)])).unwrap();
    let paired = || Stated {
        pci: (0x1d0f, 0xcd02),
        ..nvme()
    };
    type Row<'r> = (
        &'r str,
        &'r dyn Fn() -> Stated,
        &'r dyn Fn(&Record) -> Record,
        &'r dyn Fn(&Record) -> Record,
        Option<&'r str>,
    );
    let replaced = "release: the mappings file: mappings-replaced";
    let rows: [Row<'_>; 7] = [
        ("another cache name", &nvme, &renamed, &own, None),
        ("a command of kind hdd", &hdd, &own, &own, None),
        ("a command of another serial", &spare, &own, &own, None),
        ("a command of another PCI pair", &paired, &own, &own, None),
        (
            "a standing record of another capacity",
            &nvme,
            &renamed,
            &|wrote| changed(wrote, |nvme| nvme.capacity += 4096),
            Some(replaced),
        ),
        (
            "a standing record of another manifest",
            &nvme,
            &renamed,
            &|wrote| wrote.of_another_manifest(),
            Some(replaced),
        ),
        (
            "a record of another original driver",
            &nvme,
            &|record| record.restored_to("vfio-pci"),
            &own,
            Some("release: the mappings file: mappings"),
        ),
    ];
    for (what, stated, returned, stands, kept) in rows {
        let sample = Record::local();
        let cell = Planted::new(&sample, LOCAL_SERIAL, INSTANCE_STORAGE);
        let wrote = returned(&sample.approved_on(&cell.host));
        stands(&wrote).write(&cell.state);
        let attribute = on_driver(&cell.host, BDF, "nvme");
        let local = cell.local(stated());
        let stood = || {
            let attribute = std::fs::read_to_string(&attribute).unwrap();
            (cell.record(), cell.driver(), attribute)
        };
        let before = stood();
        assert!(before.0.is_some(), "{what}");
        let bound = freed(|| {
            let bound = local.bound_as(Ok(wrote.0.clone()));
            bound.map_err(|unbound| {
                assert!(!unbound.unrestored && !unbound.manifest, "{unbound:?}");
                unbound.why
            })
        });
        let why = bound.unwrap_err();
        match kept {
            None => {
                let handed = format!("{refused}: its release handed the device back");
                assert_eq!(why, handed, "{what}");
                let after = stood();
                assert_eq!((after.0, after.2.as_str()), (None, "\n"), "{what}");
                assert_eq!(after.1, before.1, "{what}: the kernel driver's link");
            }
            Some(kept) => {
                assert_eq!(why, format!("{refused}; {kept}"), "{what}");
                assert_eq!(stood(), before, "{what}");
            }
        }
        assert!(!cell.state.join(HANDOFF).exists(), "{what}");
    }
}

struct Handed {
    cell: Planted,
    local: Local,
    recorded: Recorded,
    attribute: PathBuf,
    boot: String,
}

impl Handed {
    fn new() -> Self {
        let sample = Record::local();
        let cell = Planted::new(&sample, LOCAL_SERIAL, INSTANCE_STORAGE);
        let record = sample.approved_on(&cell.host);
        record.write(&cell.state);
        let attribute = on_driver(&cell.host, BDF, "nvme");
        let local = cell.local(nvme());
        let lock = cell.lock();
        let (recorded, current) = local.held(&lock, record.pair()).unwrap().unwrap();
        assert!(current);
        let boot = record.pair().1.to_owned();
        Self {
            cell,
            local,
            recorded,
            attribute,
            boot,
        }
    }

    fn device(&self) -> (Option<Vec<u8>>, Option<PathBuf>, String) {
        let attribute = std::fs::read_to_string(&self.attribute).unwrap();
        (self.cell.record(), self.cell.driver(), attribute)
    }
}

#[test]
fn a_refused_attach_ends_with_its_code_and_one_release_and_an_unproven_stop_holds_the_device() {
    use super::super::super::measure_tests::whole;
    use super::super::super::phases::five_phases;
    use super::super::super::phases_tests::{TAPE, plan};
    use super::super::super::sim::Sim;
    use super::super::super::tape::Tape;
    use crate::storage::owner_fixture::TestPlatform;
    let _quiet = spawn_quiet();
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    for (code, expected) in [
        ("Unsupplied", "Unsupplied"),
        ("store", "open refused store"),
    ] {
        let handed = Handed::new();
        let held = handed.device();
        assert_eq!(held.2, "(null)\n");
        let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        match code {
            "store" => rig.store_refuses = true,
            _ => rig.driver_refused = Some(Refused::new(code)),
        }
        let ran = five_phases(&mut rig, &handed.cell.state, &plan, &tape, clock());
        let mut releases = 0;
        let serial = handed.recorded.serial();
        let end = concluded(Ok((ran, Stopped::Clean)), || {
            releases += 1;
            let released = handed.local.release(serial, Some(&handed.recorded));
            released.map(|_| "ok".to_owned())
        });
        assert_eq!((releases, end.released.clone()), (1, Ok("ok".to_owned())));
        let inputs = handed.cell.inputs("nvme1n1");
        let ran = end.ran.as_ref().map_err(Clone::clone);
        let record = ended(
            (&inputs, "nvme"),
            ran,
            end.released,
            unstarted,
            provenance(),
        );
        assert_eq!(record.exit, 1, "{code}");
        assert_eq!(record.record["cut"], expected, "{code}");
        let back = handed.device();
        assert_eq!((back.0, back.1, back.2.as_str()), (None, held.1, "\n"));
        assert!(handed.cell.driver().unwrap().ends_with("nvme"));
    }

    let handed = Handed::new();
    let held = handed.device();
    let scratch = Scratch::new();
    let unproven = || Stopped::Unproven("a driver's stop is unproven".to_owned());
    let end = concluded(Ok((whole(&scratch), unproven())), || {
        panic!("a release behind an unproven stop")
    });
    assert!(end.unstopped);
    let refused = "no release behind an unproven driver stop".to_owned();
    assert_eq!(end.released, Err(refused));
    let state = &handed.cell.state;
    let kept = custody_ended::<()>(state, &handed.boot, false, Ok(((), unproven())));
    assert!(matches!(kept, Ok(((), Stopped::Unproven(_)))), "{kept:?}");
    let mark = std::fs::read_to_string(state.join("cell-unstopped")).unwrap();
    assert_eq!(mark, handed.boot);
    let serial = handed.recorded.serial();
    let released = freed(|| handed.local.release(serial, None)).unwrap_err();
    assert!(released.contains("unproven in this boot"), "{released}");
    let lock = handed.cell.lock();
    let probe = probed(&handed.cell.inputs("nvme1n1").base(), &handed.local, &lock);
    assert!(probe.unwrap_err().contains("reboot the host"));
    drop(lock);
    let bound = handed
        .local
        .bound(state, &handed.recorded, &handed.boot, None)
        .map(drop);
    assert!(
        matches!(&bound, Err(untenured) if untenured.is_marked()),
        "{bound:?}"
    );
    assert_eq!(handed.device(), held);
}

fn listing(dir: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

/// The probe requires the requested serial to match the controller serial. A mismatch preserves the state directory listing and leaves the binding record absent. Only `nvme` accepts `KESTRIKE_CELL_SERIAL`.
#[test]
fn the_spare_disk_and_a_directly_attached_rotating_disk_are_refused_with_nothing_bound() {
    let record = Record::local();
    let cell = Planted::new(&record, LOCAL_SERIAL, INSTANCE_STORAGE);
    planted(
        &cell.host,
        "nvme2",
        OTHER_BDF,
        SPARE_SERIAL,
        INSTANCE_STORAGE,
    );
    let local = cell.local(nvme());
    let lock = cell.lock();
    let before = listing(&cell.state);
    let spare = probed(&cell.inputs("nvme2n1").base(), &local, &lock).unwrap_err();
    assert!(spare.starts_with("the controller: the serial "), "{spare}");
    let unstated = format!("the serial {SPARE_SERIAL:?} is not the stated one");
    assert_eq!(local.resolved(SPARE_SERIAL), Err(unstated));
    assert!(probed(&cell.inputs("nvme1n1").base(), &local, &lock).is_ok());
    assert_eq!((listing(&cell.state), cell.record()), (before, None));

    let direct = Planted::new(&Record::st1(), "AWSDIRECT0123456789", DIRECT_DISK);
    let st1 = direct.local(hdd());
    let lock = direct.lock();
    let before = listing(&direct.state);
    let refused = probed(&direct.inputs("nvme1n1").base(), &st1, &lock).unwrap_err();
    assert!(
        refused.starts_with("the controller: the serial "),
        "{refused}"
    );
    assert_eq!(st1.resolved(VOLUME_SERIAL), Err("NotFound".to_owned()));
    assert_eq!((listing(&direct.state), direct.record()), (before, None));

    let stated = hdd().named("hdd");
    assert_eq!(stated, Ok(()));
    let refused = nvme().named("hdd").unwrap_err();
    assert_eq!(
        refused,
        "kind hdd: KESTRIKE_CELL_SERIAL is stated for nvme alone"
    );
}

fn worded(state: &Path, word: &str, pairs: &[(&str, &str)]) -> Result<Local, String> {
    let binder = Binder::new(Host::system(), state.to_owned());
    Local::worded(&var(pairs), binder, word)
}

#[test]
fn each_entry_refuses_ebs_and_every_word_but_its_own_two_ahead_of_any_write_of_state() {
    let scratch = Scratch::new();
    let state = scratch.path();
    let nvme_pairs = [(VOLUME, CACHE_NAME), (SERIAL, LOCAL_SERIAL)];
    let hdd_pairs = [(VOLUME, VOLUME_ID)];
    type Pairs<'p> = &'p [(&'p str, &'p str)];
    let alone = |word: &str| format!("kind {word}: these entries bind nvme or hdd alone");
    let grammar = "KESTRIKE_CELL_SERIAL: 1 to 20 printable ASCII characters with no space and no =";
    let words: [(&str, Pairs<'_>, Result<DeviceKind, String>); 8] = [
        ("ebs", &nvme_pairs, Err(alone("ebs"))),
        ("ebs", &hdd_pairs, Err(alone("ebs"))),
        ("made", &nvme_pairs, Err(alone("made"))),
        (
            "nvme",
            &hdd_pairs,
            Err("kind nvme: KESTRIKE_CELL_SERIAL is unset".to_owned()),
        ),
        (
            "hdd",
            &nvme_pairs,
            Err("kind hdd: KESTRIKE_CELL_SERIAL is stated for nvme alone".to_owned()),
        ),
        (
            "nvme",
            &[(VOLUME, CACHE_NAME), (SERIAL, "AWS 1")],
            Err(grammar.to_owned()),
        ),
        ("nvme", &nvme_pairs, Ok(DeviceKind::Nvme)),
        ("hdd", &hdd_pairs, Ok(DeviceKind::Hdd)),
    ];
    for (word, pairs, kind) in words {
        let before = listing(state);
        let made = worded(state, word, pairs);
        assert_eq!(
            made.as_ref().map(|local| local.stated.kind),
            kind.as_ref().copied(),
            "{word}"
        );
        if let Ok(local) = made {
            assert_eq!(local.attached(word), Ok(()));
            for other in ["ebs", "made"] {
                assert_eq!(local.attached(other), Err(alone(other)), "{word}");
            }
            let (swapped, why) = match local.stated.kind {
                DeviceKind::Nvme => (
                    "hdd",
                    "kind hdd: KESTRIKE_CELL_SERIAL is stated for nvme alone",
                ),
                _ => ("nvme", "kind nvme: KESTRIKE_CELL_SERIAL is unset"),
            };
            assert_eq!(local.attached(swapped), Err(why.to_owned()), "{word}");
        }
        let binder = || Binder::new(Host::system(), state.to_owned());
        let owner = owned(&var(pairs), binder(), Some(word)).map(|owner| owner.case());
        assert_eq!(owner, kind.map(|_| OWNER_CASE), "{word}");
        let unworded = owned(&var(pairs), binder(), None).err();
        assert_eq!(
            unworded.as_deref(),
            Some("the workload's kind word"),
            "{word}"
        );
        assert_eq!(listing(state), before, "{word}");
    }
    let refused = worded(state, "ebs", &nvme_pairs).err().unwrap();
    assert_eq!(refused, "kind ebs: these entries bind nvme or hdd alone");

    let measure = include_str!("../measure.rs");
    let command = &measure[measure.find("pub(crate) fn command(").unwrap()..];
    let made = command
        .find("kind(Binder::new(host, inputs.state.clone()))")
        .unwrap();
    let refusal = command
        .find("Err(reason) => return usage(&reason),\n    };\n    let manifest")
        .unwrap();
    assert!(made < refusal && refusal < command.find("settled(&inputs.state, 0)").unwrap());
    let commands = include_str!("../commands.rs");
    let ordered = |from: &str, texts: &[&str]| {
        let body = &commands[commands.find(from).unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let places: Vec<usize> = (texts.iter())
            .map(|text| body.find(text).unwrap_or_else(|| panic!("{from}: {text}")))
            .collect();
        assert!(places.windows(2).all(|pair| pair[0] < pair[1]), "{from}");
    };
    ordered(
        "\npub(crate) fn owner_by(",
        &[
            "let (word, _, mut shape) = exercise.kinded(&workload)?;",
            "let binder = kind(binder(&exercise.base), Some(&word))?;",
            "let serial = identity_serial(&exercise.base.state, &exercise.base)?;",
            "let serial = serial_named(serial, binder.recorded_serial()?)?;",
            "unentered(&exercise.base.state, ordinal)?;",
            "serve(&exercise, (ordinal, (&serial, &loaded), &shape), &*binder)",
            "Err(reason) => usage(&reason),",
        ],
    );
    ordered(
        "\npub(crate) fn start_by<",
        &[
            "outside_state(&exercise.base.state, &given)?;",
            "reserved(&exercise.base.state, \"start\", START_RESERVE)?;",
            "let (word, workload_sha256) = worded(&exercise)?;",
            "let binder = kind(binder(&exercise.base), Some(&word))?;",
            "Err(reason) => return usage(&reason),",
            "idle(&mut units, &exercise.base)",
            "launch(\n        &exercise,\n        &held,\n        &manifest,\n        &mut units,\n        &*binder,\n        &workload_sha256,\n    )",
        ],
    );
    ordered(
        "\npub(crate) fn stop_by(",
        &[
            "match kind(binder(base), None) {",
            "Err(reason) => return usage(&reason),",
            "stop_run(",
        ],
    );

    let record = Record::sample();
    let cell = Planted::new(&record, VOLUME_SERIAL, EBS);
    record.write(&cell.state);
    let before = cell.record();
    let stop = Local::of(
        &var(&hdd_pairs),
        Binder::new(cell.host.clone(), cell.state.clone()),
    );
    let stop = stop.unwrap();
    let pair = Some((record.pair().0.to_owned(), record.pair().1.to_owned()));
    let why = "the mappings file records another kind".to_owned();
    assert_eq!(
        settle_by(&cell.state, VOLUME_SERIAL, pair, &stop),
        Settle::Refuse(why)
    );
    assert_eq!(cell.record(), before);
}

#[test]
fn start_names_this_file_s_owner_case_and_passes_the_entry_s_variables() {
    let module = module_path!().strip_prefix("kestrike::").unwrap();
    let owner = format!("{}::owner", module.strip_suffix("::tests").unwrap());
    assert_eq!(OWNER_CASE, owner);
    let binder = || Binder::new(Host::system(), PathBuf::from("/nonexistent"));
    let local = Local {
        binder: binder(),
        stated: nvme(),
    };
    assert_eq!(local.case(), OWNER_CASE);
    let named = |short: &str, value: &str| (Reader::name(short), value.to_owned());
    let passed = [named(VOLUME, CACHE_NAME), named(SERIAL, LOCAL_SERIAL)];
    assert_eq!(local.passed(), passed);
    let st1 = Local {
        binder: binder(),
        stated: hdd(),
    };
    assert_eq!(st1.passed(), [named(VOLUME, VOLUME_ID)]);
    let launch = (passed.as_slice(), [].as_slice());
    let words = super::super::super::units::cased_words("unit", 60, launch, "/x", local.case());
    let exact = words.iter().position(|word| word == "--exact").unwrap();
    assert_eq!(words[exact + 1], OWNER_CASE);
    assert!(words.contains(&format!("--setenv=KESTRIKE_CELL_SERIAL={LOCAL_SERIAL}")));
}

#[test]
fn a_record_of_a_malformed_or_empty_boot_id_is_refused_and_stands_with_its_device_unmoved() {
    let _quiet = spawn_quiet();
    let record = Record::local();
    let cell = Planted::new(&record, LOCAL_SERIAL, INSTANCE_STORAGE);
    let attribute = on_driver(&cell.host, BDF, "nvme");
    let local = cell.local(nvme());
    let (pair, base) = (record.pair(), cell.inputs("nvme1n1").base());
    let unmoved = || {
        (
            cell.record(),
            cell.driver(),
            std::fs::read(&attribute).unwrap(),
        )
    };
    let damaged = [
        "",
        "6f2a9a1c-0000-4000-8000-00000000000",
        "6F2A9A1C-0000-4000-8000-000000000009",
        "6f2a9a1c000040008000000000000009",
    ];
    for boot in damaged {
        record.write(&cell.state);
        rebooted(&cell.state, boot);
        let before = unmoved();
        let lock = cell.lock();
        let held = local.held(&lock, pair).unwrap_err();
        assert!(held.starts_with("the mappings file: "), "{boot:?}: {held}");
        assert_eq!(probed(&base, &local, &lock), Err(held), "{boot:?}");
        let admitted = local.admitted(&lock, pair, LOCAL_SERIAL, None);
        assert_eq!(admitted, Err(Refused::new("mappings")), "{boot:?}");
        drop(lock);
        let released = freed(|| local.release(LOCAL_SERIAL, None));
        let refused = "release: the mappings file: mappings".to_owned();
        assert_eq!(released, Err(refused), "{boot:?}");
        assert_eq!(unmoved(), before, "{boot:?}");
    }
    record.write(&cell.state);
    rebooted(&cell.state, "6f2a9a1c-0000-4000-8000-000000000009");
    let lock = cell.lock();
    assert!(matches!(local.held(&lock, pair), Ok(Some((_, false)))));
    let step = probed(&base, &local, &lock).map(|device| device.step);
    assert_eq!(step, Ok(Binding::RemoveThenBind));
}

#[test]
fn a_release_is_refused_where_the_stated_serial_shows_at_another_address_than_the_record_s() {
    let _quiet = spawn_quiet();
    for driver in [Some("vfio-pci"), None] {
        let sample = Record::local();
        let cell = Planted::new(&sample, SPARE_SERIAL, INSTANCE_STORAGE);
        let record = sample.approved_on(&cell.host);
        record.write(&cell.state);
        let class = cell.host.sys().join("class/nvme");
        std::fs::remove_dir_all(class.join("nvme1")).unwrap();
        let pci = cell.host.sys().join("bus/pci/devices");
        let recorded_at = match driver {
            Some(driver) => on_driver(&cell.host, BDF, driver),
            None => pci.join(BDF).join("driver_override"),
        };
        std::fs::write(&recorded_at, "(null)\n").unwrap();
        planted(
            &cell.host,
            "nvme2",
            OTHER_BDF,
            LOCAL_SERIAL,
            INSTANCE_STORAGE,
        );
        let elsewhere = on_driver(&cell.host, OTHER_BDF, "nvme");
        let local = cell.local(nvme());
        let lock = cell.lock();
        let (recorded, current) = local.held(&lock, record.pair()).unwrap().unwrap();
        assert!(current && recorded.bdf() == BDF);
        drop(lock);
        assert_eq!(local.resolved(LOCAL_SERIAL).unwrap().bdf(), OTHER_BDF);
        let stood = || {
            let read = |path: &PathBuf| std::fs::read_to_string(path).unwrap();
            let other = std::fs::read_link(pci.join(OTHER_BDF).join("driver")).ok();
            let overrides = (read(&recorded_at), read(&elsewhere));
            let links = (cell.driver(), other);
            (cell.record(), listing(&cell.state), links, overrides)
        };
        let before = stood();
        for whole in [None, Some(&recorded)] {
            let released = freed(|| local.release(LOCAL_SERIAL, whole));
            let refused = "release: the stated serial resolves at another address or namespace";
            assert_eq!(released, Err(refused.to_owned()), "{driver:?}");
            assert_eq!(stood(), before, "{driver:?}");
        }
        let unreadable = [
            (
                "release: the stated serial: Namespaces(0)",
                "nvme2/nvme2n1",
                None,
            ),
            (
                "release: the stated serial: Duplicate",
                "nvme3",
                Some("nvme3"),
            ),
        ];
        for (why, entry, twin) in unreadable {
            let kept = cell.host.sys().join("kept");
            match twin {
                Some(name) => planted(
                    &cell.host,
                    name,
                    "0000:00:1d.0",
                    LOCAL_SERIAL,
                    INSTANCE_STORAGE,
                ),
                None => std::fs::rename(class.join(entry), &kept).unwrap(),
            }
            let before = stood();
            for whole in [None, Some(&recorded)] {
                let released = freed(|| local.release(LOCAL_SERIAL, whole));
                assert_eq!(released, Err(why.to_owned()), "{driver:?}");
                assert_eq!(stood(), before, "{driver:?}: {why}");
            }
            match twin {
                Some(_) => std::fs::remove_dir_all(class.join(entry)).unwrap(),
                None => std::fs::rename(&kept, class.join(entry)).unwrap(),
            }
        }
        std::fs::remove_dir_all(class.join("nvme2")).unwrap();
        let kept = cell.host.sys().join("kept");
        std::fs::rename(&class, &kept).unwrap();
        std::fs::write(&class, "").unwrap();
        let unread = stood();
        let released = freed(|| local.release(LOCAL_SERIAL, Some(&recorded)));
        let why = "release: the stated serial: Unverifiable(\"controllers\")";
        assert_eq!(released, Err(why.to_owned()), "{driver:?}");
        assert_eq!(stood(), unread, "{driver:?}");
        std::fs::remove_file(&class).unwrap();
        std::fs::rename(&kept, &class).unwrap();
        assert_eq!(local.resolved(LOCAL_SERIAL), Err("NotFound".to_owned()));
        let released = freed(|| local.release(LOCAL_SERIAL, Some(&recorded)));
        let unshown =
            "release: override failed: the recorded address does not show the recorded device";
        let (reached, restored) = match driver {
            Some(_) => ("release: VfioGroup(", "(null)\n"),
            None => (unshown, "nvme"),
        };
        let refused = released.unwrap_err();
        assert!(refused.starts_with(reached), "{driver:?}: {refused}");
        let after = stood();
        assert_eq!((&after.0, &after.1), (&before.0, &before.1), "{driver:?}");
        assert_eq!(after.3, (restored.to_owned(), "(null)\n".to_owned()));
    }
}

struct Cycle {
    _scratch: Scratch,
    state: PathBuf,
    host: Host,
    vars: HashMap<String, String>,
    word: String,
    guarded: bool,
}

impl Cycle {
    fn of(word: &str, pairs: &[(&str, &str)], serial: &str) -> Self {
        use super::super::super::commands_tests::{launch_data, private_scratch};
        use super::super::super::exercise::{record_name, start_record};
        use super::super::super::{record, state as files};
        // The rows through the commands' guard run in the host's PID namespace alone, on a scratch the commands
        // admit; outside it no such scratch is selected.
        let in_host = Host::system().in_initial_pid_namespace().ok() == Some(true);
        let scratch = match in_host {
            true => private_scratch(),
            false => Scratch::new(),
        };
        let state = scratch.path().join("state");
        std::fs::create_dir(&state).unwrap();
        let private = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(&state, private).unwrap();
        let host = made_host(
            &scratch.path().join("host"),
            super::super::INSTANCE,
            super::super::BOOT,
        );
        let workload = include_str!("../fixtures/workload.json");
        let workload = workload.replacen("\"made-warm\"", &format!("\"{word}\""), 1);
        assert!(
            workload.contains(&format!("\"kind\": \"{word}\"")),
            "{word}"
        );
        let path = scratch.path().join("workload.json");
        std::fs::write(&path, &workload).unwrap();
        let mut vars = variables(&state);
        let named = |short: &str| Reader::name(short);
        vars.insert(named("WORKLOAD"), path.to_str().unwrap().to_owned());
        launch_data(&mut vars, workload.as_bytes());
        let launch = super::super::super::commands_tests::launch_at(&state);
        vars.extend(launch.expect("the state directory stands").passed());
        vars.extend(
            pairs
                .iter()
                .map(|(short, value)| (named(short), (*value).to_owned())),
        );
        let base = Reader(&|name| vars.get(name).map(std::ffi::OsString::from))
            .base()
            .unwrap();
        let ruled = ruled_by(&base, euid());
        let guarded = in_host && ruled.is_ok();
        if !guarded {
            eprintln!(
                "skipped: the rows through the commands' guard need the host's PID namespace and a state path the \
                 commands admit (host's namespace {in_host}, the state path {ruled:?})"
            );
        }
        let identity = record::identity(&base, serial, "nvme1n1");
        files::publish(&state, record::IDENTITY, identity.as_bytes()).unwrap();
        let boot = super::super::BOOT;
        let start = start_record(&base, 1, boot, (1_000_000, None, None), true);
        files::publish(&state, &record_name("start", 1), start.as_bytes()).unwrap();
        Self {
            _scratch: scratch,
            state,
            host,
            vars,
            word: word.to_owned(),
            guarded,
        }
    }

    fn stood(&self) -> (Vec<std::ffi::OsString>, Option<Vec<u8>>) {
        (
            listing(&self.state),
            std::fs::read(mappings_path(&self.state)).ok(),
        )
    }

    fn binder(&self) -> Binder {
        Binder::new(self.host.clone(), self.state.clone())
    }

    fn recorded(&self) -> Result<Option<String>, String> {
        let var = |name: &str| self.vars.get(name).map(std::ffi::OsString::from);
        Local::worded(&var, self.binder(), &self.word)?.recorded_serial()
    }

    fn owner(&self) -> (i32, Vec<(String, &'static str)>) {
        let var = |name: &str| self.vars.get(name).map(std::ffi::OsString::from);
        let before = self.stood();
        let mut seen = Vec::new();
        let caller = (euid(), (0, &Host::system()));
        let kind = |made: Binder, word: Option<&str>| {
            assert_eq!(word, Some(self.word.as_str()));
            // The owner makes its binder of the directory it entered, spelled as the descriptor it holds.
            let spelled = made.state_dir().starts_with("/proc/thread-self/fd");
            assert!(spelled, "{}", made.state_dir().display());
            let entered = std::fs::canonicalize(made.state_dir()).unwrap();
            assert_eq!(entered, std::fs::canonicalize(&self.state).unwrap());
            owned(&var, self.binder(), word)
        };
        let exit = owner_by(&var, caller, &kind, |_, turn, owner| {
            let pair = turn.2.cpus;
            let placed = pair.is_some_and(|pair| of_this_thread(&pair));
            assert!(placed, "{}: the served shape's pair: {pair:?}", self.word);
            seen.push((turn.1.0.to_owned(), owner.case()));
            0
        });
        assert_eq!(self.stood(), before, "the owner's reads write nothing");
        (exit, seen)
    }
}

fn of_instance(record: &Record, instance: &str) -> Record {
    Record(crate::bind::Mappings {
        instance: instance.to_owned(),
        ..record.clone().0
    })
}

fn reinstanced(state: &Path, instance: &str) {
    let path = mappings_path(state);
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<String> = (text.lines())
        .map(|line| match line.starts_with("instance=") {
            true => format!("instance={instance}"),
            false => line.to_owned(),
        })
        .collect();
    assert_ne!(lines.join("\n"), text.trim_end(), "{instance:?}");
    std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
}

#[test]
fn the_owner_of_each_kind_reaches_its_serve_over_the_record_its_start_wrote() {
    if let Err(premise) = on_two_low_cpus(|| the_owner_s_rows(true)) {
        eprintln!("skipped: the owner's serve rows: {premise}");
        the_owner_s_rows(false);
    }
}

fn the_owner_s_rows(served: bool) {
    let serves = |cycle: &Cycle| cycle.guarded && served;
    let nvme_pairs = [(VOLUME, CACHE_NAME), (SERIAL, LOCAL_SERIAL)];
    let hdd_pairs = [(VOLUME, VOLUME_ID)];
    type Row<'r> = (&'r str, &'r [(&'r str, &'r str)], &'r str, Record, Record);
    let rows: [Row<'_>; 2] = [
        (
            "nvme",
            &nvme_pairs,
            LOCAL_SERIAL,
            Record::local(),
            Record::st1(),
        ),
        (
            "hdd",
            &hdd_pairs,
            VOLUME_SERIAL,
            Record::st1(),
            Record::sample(),
        ),
    ];
    for (word, pairs, serial, own, other) in rows {
        let cycle = Cycle::of(word, pairs, serial);
        let reached = (0, vec![(serial.to_owned(), OWNER_CASE)]);
        let admitted = |recorded: Option<&str>| {
            let read = cycle.recorded();
            let read = read.as_ref().map(|read| read.as_deref());
            assert_eq!(read, Ok(recorded), "{word}");
            if serves(&cycle) {
                assert_eq!(cycle.owner(), reached, "{word}: {recorded:?}");
            }
        };
        let refused = |why: &str, row: &str| {
            assert_eq!(cycle.recorded(), Err(why.to_owned()), "{word}: {row}");
            if serves(&cycle) {
                assert_eq!(cycle.owner(), (2, Vec::new()), "{word}: {row}");
            }
        };
        admitted(None);
        own.write(&cycle.state);
        admitted(Some(serial));
        rebooted(&cycle.state, EARLIER_BOOT);
        admitted(Some(serial));
        let renamed = changed(&own, |nvme| nvme.pci = (0x1d0f, 0xcd02));
        let refusals = [
            (other, "the mappings file records another kind"),
            (renamed, "the mappings file records another PCI pair"),
            (own.with_eni(), "the mappings file records an ENI"),
            (
                of_instance(&own, OTHER_INSTANCE),
                "the mappings record: Instance",
            ),
        ];
        for (record, why) in refusals {
            record.write(&cycle.state);
            refused(why, why);
        }
        own.write_in_the_other_format(&cycle.state);
        refused("the mappings record: Version", "the other format");
        for boot in DAMAGED_BOOTS {
            own.write(&cycle.state);
            rebooted(&cycle.state, boot);
            refused("the mappings record: Boot", boot);
        }
        for instance in DAMAGED_INSTANCES {
            own.write(&cycle.state);
            reinstanced(&cycle.state, instance);
            refused("the mappings record: Instance", instance);
        }
        let foreign = Cycle::of(word, pairs, SPARE_SERIAL);
        if serves(&foreign) {
            let unrecorded = (0, vec![(SPARE_SERIAL.to_owned(), OWNER_CASE)]);
            assert_eq!(foreign.owner(), unrecorded, "{word}: no record");
        }
        own.write(&foreign.state);
        assert_eq!(foreign.recorded(), Ok(Some(serial.to_owned())), "{word}");
        if serves(&foreign) {
            assert_eq!(foreign.owner(), (2, Vec::new()), "{word}");
        }
    }
}

struct Running {
    live: Vec<String>,
    stopped: Vec<String>,
}

impl super::super::super::units::Units for Running {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<super::super::super::units::Live>, String> {
        self.live.retain(|unit| !self.stopped.contains(unit));
        let shown = |unit: &String| super::super::super::units::Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok(self.live.iter().map(shown).collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<super::super::super::units::Stopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(super::super::super::units::Stopped::Ended)
    }
}

#[test]
fn a_stop_refuses_a_record_of_another_kind_or_stated_part_ahead_of_any_unit_s_stop() {
    let _quiet = spawn_quiet();
    let hdd_pairs = [(VOLUME, VOLUME_ID)];
    let other_volume = changed(&Record::st1(), |nvme| {
        nvme.volume = "vol-0123456789abcdef1".to_owned()
    });
    let another = |part: &str| Some(format!("the mappings file records another {part}"));
    let unread = Some("the mappings record: Version".to_owned());
    let unheld = "the state directory's device has another serial than the stated one";
    let damaged = Some("the mappings record: Boot".to_owned());
    let foreign = Some("the mappings record: Instance".to_owned());
    type Plant = Box<dyn Fn(&Path)>;
    let wrote = |record: Record| -> Plant { Box::new(move |state| record.write(state)) };
    let booted = |boot: &'static str| -> Plant {
        Box::new(move |state| {
            Record::st1().write(state);
            rebooted(state, boot);
        })
    };
    let other_format: Plant = Box::new(|state| Record::st1().write_in_the_other_format(state));
    let mut rows: Vec<(Plant, &str, Option<String>)> = vec![
        (wrote(Record::sample()), VOLUME_SERIAL, another("kind")),
        (wrote(Record::local()), VOLUME_SERIAL, another("kind")),
        (
            wrote(other_volume),
            VOLUME_SERIAL,
            another("cache name or volume ID"),
        ),
        (other_format, VOLUME_SERIAL, unread),
        (
            Box::new(|_| {}),
            "vol0123456789abcdef1",
            Some(unheld.to_owned()),
        ),
        (
            wrote(of_instance(&Record::st1(), OTHER_INSTANCE)),
            VOLUME_SERIAL,
            foreign,
        ),
        (wrote(Record::st1()), VOLUME_SERIAL, None),
        (booted(EARLIER_BOOT), VOLUME_SERIAL, None),
        (Box::new(|_| {}), VOLUME_SERIAL, None),
    ];
    rows.extend(DAMAGED_BOOTS.map(|boot| (booted(boot), VOLUME_SERIAL, damaged.clone())));
    let instanced = |instance: &'static str| -> Plant {
        Box::new(move |state| {
            Record::st1().write(state);
            reinstanced(state, instance);
        })
    };
    let foreign = Some("the mappings record: Instance".to_owned());
    rows.extend(DAMAGED_INSTANCES.map(|text| (instanced(text), VOLUME_SERIAL, foreign.clone())));
    for (at, (plant, serial, refusal)) in rows.into_iter().enumerate() {
        let cycle = Cycle::of("hdd", &hdd_pairs, serial);
        plant(&cycle.state);
        let (workload, limit) = (Reader::name("WORKLOAD"), Reader::name("LIMIT_S"));
        let var = |name: &str| match name {
            name if name == limit => Some(std::ffi::OsString::from("1")),
            name => (cycle.vars.get(name))
                .filter(|_| name != workload)
                .map(std::ffi::OsString::from),
        };
        let made = stopping(&var, cycle.binder());
        assert_eq!(made.err(), refusal, "row {at}");
        if !cycle.guarded {
            continue;
        }
        let base = Reader(&var).base().unwrap();
        let unit = super::super::super::units::unit_name(&base, 1);
        let mut units = Running {
            live: vec![unit.clone()],
            stopped: Vec::new(),
        };
        let before = cycle.stood();
        let caller = (euid(), (0, &Host::system()));
        let kind = |made: Binder, word: Option<&str>| {
            assert_eq!(word, None, "stop is given no kind word");
            assert_eq!(made.state_dir(), cycle.state);
            stopping(&var, cycle.binder())
        };
        let mut stepped = (1..).map(|reading: u64| Some(reading * 100_000));
        let exit = stop_by(&base, caller, &kind, &mut units, &mut || stepped.next()?);
        match refusal {
            Some(_) => {
                assert_eq!((exit, units.stopped.len()), (2, 0), "row {at}");
                assert_eq!(cycle.stood(), before, "row {at}");
            }
            None => assert_eq!((exit, &units.stopped), (1, &vec![unit]), "row {at}"),
        }
    }
    let nvme_pairs = [(VOLUME, CACHE_NAME), (SERIAL, LOCAL_SERIAL)];
    let stated = |cycle: &Cycle| {
        let var = |name: &str| cycle.vars.get(name).map(std::ffi::OsString::from);
        stopping(&var, cycle.binder()).err()
    };
    let other = Cycle::of("nvme", &nvme_pairs, SPARE_SERIAL);
    assert_eq!(stated(&other).as_deref(), Some(unheld));
    let own = Cycle::of("nvme", &nvme_pairs, LOCAL_SERIAL);
    Record::local().write(&own.state);
    let lock = freed(|| OwnerLock::acquire(&own.state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    assert_eq!(stated(&own), None, "a live owner holds the lock");
    drop(lock);
    let identity = own.state.join(super::super::super::record::IDENTITY);
    std::fs::remove_file(identity).unwrap();
    assert_eq!(
        stated(&own),
        None,
        "stop ends the units over no identity record"
    );
}

#[test]
fn the_attach_s_admission_refuses_a_record_that_is_not_the_whole_admitted_one() {
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    let state = &handed.cell.state;
    let before = handed.device();
    let bound_with = |whole: &Recorded, cpus| {
        let tenure = handed
            .local
            .bound(state, whole, &handed.boot, cpus)
            .map(drop);
        let refused = tenure.unwrap_err();
        (refused.is_marked(), refused.why().to_owned())
    };
    let bound = |whole: &Recorded| bound_with(whole, None);
    let refused = |code: &str| (false, code.to_owned());
    assert_eq!(bound(&handed.recorded), refused("recovery-cpus"));
    let beyond = spdk_sys::RTE_MAX_LCORE;
    let pair = cpus_of(Ok(CpuSet::from_cpus(&[5]).unwrap()), Ok(beyond)).unwrap();
    assert_eq!(
        bound_with(&handed.recorded, Some(pair)),
        refused("environment")
    );
    drop(handed.cell.lock());
    assert_eq!(handed.device(), before);
    let elsewhere = moved(&handed.recorded, OTHER_BDF);
    let mut renumbered = handed.recorded.clone();
    renumbered.0.nsid = 2;
    for whole in [&elsewhere, &renumbered] {
        assert_eq!(bound(whole), refused("mappings-volume"));
    }
    let lock = handed.cell.lock();
    assert_eq!(bound(&handed.recorded), refused("lock"));
    drop(lock);
    drop(handed.cell.lock());
    assert_eq!(handed.device(), before);
    rebooted(state, "6f2a9a1c-0000-4000-8000-000000000009");
    let stale = handed.device();
    assert_eq!(bound(&handed.recorded), refused("mappings"));
    assert_eq!(handed.device(), stale);
    Record::local().approved_on(&handed.cell.host).write(state);
    assert_eq!(handed.device(), before);
    let identity = handed.cell.host.sys().join("devices/virtual/dmi/id");
    std::fs::remove_file(identity.join("board_asset_tag")).unwrap();
    assert_eq!(bound(&handed.recorded), refused("host"));
    assert_eq!(handed.device(), before);
}

#[test]
fn a_release_leaves_a_controller_on_the_kernel_driver_that_is_not_the_recorded_device() {
    let _quiet = spawn_quiet();
    let padded = |serial: &str| format!("{serial:<20}\n");
    let guarded =
        "release: override failed: the recorded address does not show the recorded device";
    let elsewhere = "release: the stated serial resolves at another address or namespace";
    let rows = [
        ("class/nvme/nvme1/serial", padded(SPARE_SERIAL), guarded),
        ("class/nvme/nvme1/nvme1n1/nsid", "2\n".to_owned(), elsewhere),
        ("class/nvme/nvme1/nvme1n1/size", "8\n".to_owned(), elsewhere),
    ];
    for (attribute, text, why) in rows {
        let handed = Handed::new();
        let path = handed.cell.host.sys().join(attribute);
        let kept = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text).unwrap();
        let before = (handed.device(), listing(&handed.cell.state));
        let release = || freed(|| handed.local.release(LOCAL_SERIAL, Some(&handed.recorded)));
        let refused = release().unwrap_err();
        assert!(refused.starts_with(why), "{attribute}: {refused}");
        assert_eq!((handed.device(), listing(&handed.cell.state)), before);
        drop(handed.cell.lock());
        std::fs::write(&path, kept).unwrap();
        assert_eq!(release().as_ref(), Ok(&handed.recorded), "{attribute}");
        let back = handed.device();
        assert_eq!((back.0, back.2.as_str()), (None, "\n"), "{attribute}");
    }
}

#[test]
fn a_release_under_the_owner_lock_of_another_state_directory_is_refused_with_both_as_they_stood() {
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    let state = &handed.cell.state;
    super::super::super::measure::mark(state, &handed.boot).unwrap();
    let (empty, link) = (state.with_file_name("other"), state.with_file_name("link"));
    std::fs::create_dir(&empty).unwrap();
    std::os::unix::fs::symlink(state, &link).unwrap();
    let over = |dir: &Path| Local {
        binder: Binder::new(handed.cell.host.clone(), dir.to_owned()),
        stated: nvme(),
    };
    let stood = || (handed.device(), listing(state), listing(&empty));
    let before = stood();
    let refused = "release: the owner lock is of another state directory".to_owned();
    for whole in [None, Some(&handed.recorded)] {
        let released = over(&empty).released_under(handed.cell.lock(), LOCAL_SERIAL, whole);
        assert_eq!(released, Err(refused.clone()));
        assert_eq!(stood(), before);
    }
    for dir in [state, &link] {
        let released = over(dir).released_under(handed.cell.lock(), LOCAL_SERIAL, None);
        let marked = released.unwrap_err();
        assert!(marked.contains("unproven in this boot"), "{marked}");
        assert_eq!(stood(), before);
    }
}

#[test]
fn a_handoff_copy_replaced_or_removed_ahead_of_the_product_s_read_keeps_the_record_and_every_device()
 {
    let _quiet = spawn_quiet();
    let elsewhere = "release: override failed: the write names another address than the record's";
    let unshown =
        "release: override failed: the recorded address does not show the recorded device";
    type Change = fn(&mut NvmeBinding);
    let rows: [(&str, Option<Change>, &str, &str); 5] = [
        ("removed", None, "release: Mappings(", "nvme"),
        (
            "another address",
            Some(|nvme| nvme.bdf = OTHER_BDF.to_owned()),
            elsewhere,
            "nvme",
        ),
        (
            "another address under the recorded address as its override",
            Some(|nvme| {
                nvme.bdf = OTHER_BDF.to_owned();
                nvme.original_override = Some(BDF.to_owned());
            }),
            elsewhere,
            "nvme",
        ),
        (
            "another override",
            Some(|nvme| nvme.original_override = Some("pci-stub".to_owned())),
            unshown,
            "nvme",
        ),
        (
            "another original driver, which holds the function",
            Some(|nvme| nvme.original_driver = "uio_pci_generic".to_owned()),
            "release: Mappings(Format(\"original_driver\"))",
            "uio_pci_generic",
        ),
    ];
    for (row, change, why, driver) in rows {
        let handed = Handed::new();
        let (state, host) = (&handed.cell.state, &handed.cell.host);
        let link = handed.attribute.with_file_name("driver");
        let relinked = |driver: &str| {
            std::fs::remove_file(&link).unwrap();
            on_driver(host, BDF, driver);
        };
        relinked(driver);
        planted(host, "nvme2", OTHER_BDF, SPARE_SERIAL, INSTANCE_STORAGE);
        let other = on_driver(host, OTHER_BDF, "nvme");
        let aside = state.with_file_name("aside");
        std::fs::create_dir(&aside).unwrap();
        let record = Record::local().approved_on(host);
        if let Some(change) = change {
            changed(&record, change).write(&aside);
        }
        let (staged, copy) = (mappings_path(&aside), mappings_path(&state.join(HANDOFF)));
        let stood = || {
            let elsewhere = std::fs::read_to_string(&other).unwrap();
            (handed.device(), listing(state), elsewhere)
        };
        let before = stood();
        let mut pending = true;
        let swap = move |step: RecordStep| {
            if pending && step == RecordStep::DirectorySync && copy.exists() {
                match change {
                    Some(_) => std::fs::rename(&staged, &copy).unwrap(),
                    None => std::fs::remove_file(&copy).unwrap(),
                }
                pending = false;
            }
        };
        let release = || freed(|| handed.local.release(LOCAL_SERIAL, Some(&handed.recorded)));
        let (released, _) = scripted(Vec::new(), Box::new(swap), release);
        let refused = released.expect_err(row);
        assert!(refused.starts_with(why), "{row}: {refused}");
        assert_eq!(stood(), before, "{row}");
        relinked("nvme");
        drop(handed.cell.lock());
        let lock = handed.cell.lock();
        let forward =
            Owner::release_under(&handed.local, lock, LOCAL_SERIAL, Some(&handed.recorded));
        assert_eq!(forward.as_ref(), Ok(&handed.recorded), "{row}");
        let back = stood();
        assert_eq!((back.0.0, back.0.2.as_str()), (None, "\n"), "{row}");
        assert_eq!(back.2, before.2, "{row}");
    }
}

#[test]
fn an_override_write_behind_the_release_s_own_bind_needs_the_recorded_device_shown() {
    use crate::bind::Kernel;
    let others = [
        ("class/nvme/nvme1/serial", format!("{SPARE_SERIAL:<20}\n")),
        ("class/nvme/nvme1/nvme1n1/nsid", "2\n".to_owned()),
        ("class/nvme/nvme1/nvme1n1/size", "8\n".to_owned()),
    ];
    for (linked, at) in [(true, 0), (false, 0), (true, 1), (false, 2)] {
        let (attribute, text) = &others[at];
        let row = format!("{linked} {attribute}");
        let handed = Handed::new();
        let sys = handed.cell.host.sys();
        let bind = sys.join("bus/pci/drivers/nvme/bind");
        let shown = sys.join(attribute);
        let kept = std::fs::read_to_string(&shown).unwrap();
        std::fs::write(&shown, text).unwrap();
        let other = on_driver(&handed.cell.host, OTHER_BDF, "nvme");
        let link = handed.attribute.with_file_name("driver");
        let driver = std::fs::read_link(&link).unwrap();
        if !linked {
            std::fs::remove_file(&link).unwrap();
        }
        let found = super::Restoring::of(&handed.local, &handed.recorded);
        let read = |path: &PathBuf| std::fs::read_to_string(path).unwrap();
        let first = found.write(&handed.attribute, "nvme");
        let first = first.map_err(|refused| refused.kind());
        let (ahead, standing) = match linked {
            true => (Err(std::io::ErrorKind::InvalidData), "(null)\n"),
            false => (Ok(()), "nvme"),
        };
        assert_eq!(first, ahead, "{row}");
        assert_eq!(read(&handed.attribute), standing, "{row}");
        for (path, value) in [(&other, "\n"), (&bind, OTHER_BDF)] {
            let refused = found.write(path, value).unwrap_err();
            assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
        }
        assert_eq!(read(&other), "(null)\n");
        found.write(&bind, BDF).unwrap();
        assert_eq!(read(&bind), BDF, "{row}");
        for value in ["\n", "nvme"] {
            let unlinked = found.write(&handed.attribute, value).unwrap_err();
            assert_eq!(unlinked.kind(), std::io::ErrorKind::InvalidData, "{row}");
        }
        if !linked {
            std::os::unix::fs::symlink(&driver, &link).unwrap();
        }
        let last = found.write(&handed.attribute, "\n").unwrap_err();
        assert_eq!(last.kind(), std::io::ErrorKind::InvalidData, "{row}");
        assert_eq!(read(&handed.attribute), standing, "{row}");
        std::fs::write(&shown, kept).unwrap();
        found.write(&handed.attribute, "\n").unwrap();
        assert_eq!(read(&handed.attribute), "\n", "{row}");
    }
}

#[test]
fn an_override_write_follows_the_live_driver_of_the_recorded_address_and_the_admitted_override() {
    use crate::bind::Kernel;
    let handed = Handed::new();
    let sys = handed.cell.host.sys();
    let found = super::Restoring::of(&handed.local, &handed.recorded);
    let read = |path: &PathBuf| std::fs::read_to_string(path).unwrap();
    let refused = |path: &PathBuf, value: &str| found.write(path, value).map_err(|why| why.kind());
    let unshown = Err(std::io::ErrorKind::InvalidData);
    let elsewhere = Err(std::io::ErrorKind::InvalidInput);
    for value in ["vfio-pci", "nvme", ""] {
        assert_eq!(refused(&handed.attribute, value), unshown, "{value:?}");
    }
    let link = handed.attribute.with_file_name("driver");
    let driver = std::fs::read_link(&link).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::fs::write(&link, "").unwrap();
    for value in ["\n", "nvme"] {
        assert_eq!(refused(&handed.attribute, value), unshown, "{value:?}");
    }
    std::fs::remove_file(&link).unwrap();
    for value in ["\n", "vfio-pci"] {
        assert_eq!(refused(&handed.attribute, value), unshown, "{value:?}");
    }
    let drivers = sys.join("bus/pci/drivers");
    std::fs::create_dir_all(drivers.join("vfio-pci")).unwrap();
    std::os::unix::fs::symlink(drivers.join("vfio-pci"), &link).unwrap();
    for value in ["\n", "nvme", "vfio-pci"] {
        assert_eq!(refused(&handed.attribute, value), unshown, "{value:?}");
    }
    assert_eq!(read(&handed.attribute), "(null)\n");
    let unbind = drivers.join("vfio-pci/unbind");
    let kernel_unbind = drivers.join("nvme/unbind");
    let sibling = handed.attribute.with_file_name("reset");
    for (path, value) in [(&unbind, OTHER_BDF), (&kernel_unbind, BDF), (&sibling, BDF)] {
        assert_eq!(refused(path, value), elsewhere, "{path:?}");
        assert!(!path.exists(), "{path:?}");
    }
    assert_eq!(refused(&unbind, BDF), Ok(()));
    assert_eq!(read(&unbind), BDF);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&driver, &link).unwrap();
    assert_eq!(refused(&handed.attribute, "\n"), Ok(()));
    assert_eq!(read(&handed.attribute), "\n");
}

#[test]
fn a_serial_outside_utf_8_is_refused_and_an_unset_serial_alone_selects_hdd() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let broken = || Some(OsString::from_vec(vec![b'A', 0xff]));
    let text = |value: &str| Some(OsString::from(value));
    let (volume, serial) = (Reader::name(VOLUME), Reader::name(SERIAL));
    let read = |given: Option<OsString>, stated: Option<OsString>| {
        let stated = read_stated(&|name| match name {
            name if name == volume => given.clone(),
            name if name == serial => stated.clone(),
            _ => None,
        });
        stated.map(|stated| stated.kind)
    };
    assert_eq!(read(text(VOLUME_ID), None), Ok(DeviceKind::Hdd));
    let nvme = read(text(CACHE_NAME), text(LOCAL_SERIAL));
    assert_eq!(nvme, Ok(DeviceKind::Nvme));
    let refused = read(text(VOLUME_ID), broken()).unwrap_err();
    assert!(refused.starts_with(&serial), "{refused}");
    let refused = read(broken(), None).unwrap_err();
    assert!(refused.starts_with(&volume), "{refused}");
}

#[test]
fn the_stated_pci_pair_is_the_one_of_the_binder_s_own_host() {
    use crate::bind::ControllerIdentity;
    let scratch = Scratch::new();
    let own = made_host(scratch.path(), super::super::INSTANCE, super::super::BOOT);
    let other = ControllerIdentity {
        pci: (0x1d0f, 0x8062),
        ..ControllerIdentity::EBS
    };
    let renumbered = Host(own.0.clone().expecting(other));
    let pci = |host: &Host, pairs: &[(&str, &str)]| {
        let binder = Binder::new(host.clone(), scratch.path().to_owned());
        Local::of(&var(pairs), binder).unwrap().stated.pci
    };
    let hdd_pairs = [(VOLUME, VOLUME_ID)];
    assert_eq!(pci(&own, &hdd_pairs), (0x1d0f, 0x8061));
    assert_eq!(pci(&renumbered, &hdd_pairs), (0x1d0f, 0x8062));
    let nvme_pairs = [(VOLUME, CACHE_NAME), (SERIAL, LOCAL_SERIAL)];
    for host in [&own, &renumbered] {
        assert_eq!(pci(host, &nvme_pairs), (0x1d0f, 0xcd01));
    }
}

#[test]
fn an_exit_2_of_each_entry_ends_with_its_own_case_path_and_its_two_variables() {
    use super::super::super::commands_tests::{child_of, full_device};
    assert_eq!(super::super::super::tools::children_awaited(), Ok(()));
    let cases = OWNER_CASE.strip_suffix("owner").unwrap();
    let scratch = Scratch::new();
    let entered = |case: &str, stderr: std::fs::File| {
        child_of(&format!("{cases}{case}"), |entry| {
            entry.arg("--ignored").stderr(stderr);
            for (name, _) in std::env::vars_os() {
                if name.to_string_lossy().starts_with("KESTRIKE_CELL_") {
                    entry.env_remove(name);
                }
            }
        })
    };
    for case in ["measure", "owner", "start", "stop"] {
        let own = format!("  <test executable> --ignored --exact {cases}{case} --nocapture");
        let written = scratch.path().join(case);
        let ended = entered(case, std::fs::File::create_new(&written).unwrap());
        assert_eq!(ended.code(), Some(2), "{case}: {ended}");
        let told = std::fs::read_to_string(&written).unwrap();
        let lines: Vec<&str> = told.lines().collect();
        let run = lines.iter().rposition(|line| line.contains(" --exact "));
        let run = run.unwrap_or_else(|| panic!("{case}: {told}"));
        assert_eq!(lines[run], own, "{case}: {told}");
        let held = |name: &str, words: [&str; 2]| {
            let stated = format!("  {} ", Reader::name(name));
            let line = lines[run..].iter().find(|line| line.starts_with(&stated));
            line.is_some_and(|line| words.iter().all(|word| line.contains(word)))
        };
        let volume = ["the cache's name under nvme", "the volume ID under hdd"];
        assert!(held(VOLUME, volume), "{case}: {told}");
        let serial = ["the disk's serial under nvme", "unset under hdd"];
        assert!(held(SERIAL, serial), "{case}: {told}");
    }
    let unwritten = entered("measure", full_device());
    assert_eq!(
        unwritten.code(),
        Some(2),
        "an error stream that takes no byte"
    );
}

#[test]
fn each_entry_runs_its_own_command_over_its_own_factory_behind_the_two_signal_dispositions() {
    let kinds = include_str!("kinds.rs");
    let body = |from: &str| {
        let at = &kinds[kinds.find(from).unwrap_or_else(|| panic!("{from}"))..];
        &at[..at.find("\n}\n").unwrap()]
    };
    let run = body("\nfn run(");
    let set = run
        .find("match limits_as_errors().and_then(|()| children_awaited()) {")
        .unwrap();
    let read = "command(&|name| std::env::var_os(name))";
    assert!(
        set < run.find(&format!("Ok(()) => {read}")).unwrap(),
        "{run}"
    );
    assert_eq!(run.matches("command(").count(), 1, "{run}");
    for case in ["owner", "start", "stop"] {
        let call = format!("    run(\"{case}\", {case}_command);");
        assert!(body(&format!("\nfn {case}() {{")).contains(&call), "{case}");
        assert_eq!(kinds.matches(&call).count(), 1, "{case}");
    }
    assert!(body("\nfn measure() {").contains(&format!("measure_{read}")));
    assert_eq!(kinds.matches("measure_command(").count(), 2);
    let calls = [
        (
            "\nfn measure_command(",
            "Local::of(var, binder).map(|local| Box::new(local) as Box<dyn Steps>)",
        ),
        (
            "\nfn owned(",
            "Local::worded(var, binder, word).map(|local| Box::new(local) as Box<dyn Owner>)",
        ),
        (
            "\nfn owner_command(",
            "owner_of(var, &|binder, word| owned(var, binder, word))",
        ),
        (
            "\nfn start_command(",
            "start_of(var, &|binder, word| owned(var, binder, word))",
        ),
        (
            "\nfn stop_command(",
            "stop_of(var, &|binder, _| stopping(var, binder))",
        ),
        ("\nfn stopping(", "Local::of(var, binder)?"),
    ];
    for (entry, call) in calls {
        assert!(body(entry).contains(call), "{entry}");
    }
    for read in ["WORKLOAD", "Workload"] {
        assert!(!kinds.contains(read), "{read}");
    }
    let stopping = body("\nfn stopping(");
    for workload in ["worded(", " owned(", "WORKLOAD"] {
        assert!(!stopping.contains(workload), "{workload}");
    }
    assert_eq!(kinds.matches("std::process::exit(").count(), 2);
}

#[test]
fn the_release_its_guard_the_admission_and_the_read_follow_the_binding_file_s_in_listed_replacements()
 {
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let (binding, kinds) = (include_str!("../binding.rs"), include_str!("kinds.rs"));
    let between = |source: &str, from: &str, to: &str| {
        let at = &source[source.find(from).unwrap_or_else(|| panic!("{from}"))..];
        tokens(&at[..at.find(to).unwrap()])
    };
    let replaced = |theirs: String, pairs: &[(&str, &str)]| {
        pairs.iter().fold(theirs, |text, (old, new)| {
            assert_eq!(text.matches(old).count(), 1, "{old}");
            text.replacen(old, new, 1)
        })
    };
    let lookup = (
        tokens("let live = (self.host.shown(serial)).map_err(|error| format!(\"\"))?;"),
        tokens(
            "let live = match self.host().0.resolve(&self.stated.request()) { \
             Err(IdentityError::NotFound) => None, \
             found => Some(found.map_err(|error| format!(\"\"))?), };",
        ),
    );
    for label in [
        "step: \"mappings\",",
        "Err(IdentityError::NotFound) => None,",
    ] {
        assert_eq!(kinds.matches(label).count(), 1, "{label}");
    }
    for label in [
        "step: \"mappings\",",
        "Err(IdentityError::NotFound) => Ok(None),",
    ] {
        assert_eq!(binding.matches(label).count(), 1, "{label}");
    }
    let admission = "admitted_record(&lock,(&instance,&boot),serial,whole)";
    let locked = replaced(
        between(
            binding,
            "let lock = OwnerLock::acquire(&self.state_dir)",
            "\n    }\n",
        ),
        &[
            (
                "OwnerLock::acquire(&self.state_dir)",
                "OwnerLock::acquire(self.state_dir())",
            ),
            ("self.release_under(", "self.released_under("),
        ],
    );
    let ours = "let lock = OwnerLock::acquire(self.state_dir())";
    assert_eq!(between(kinds, ours, "\n    }\n"), locked);
    let release = replaced(
        between(binding, "pub(crate) fn release_under(", "\n    }\n"),
        &[
            ("pub(crate)fnrelease_under(", "fnreleased_under("),
            (
                "fs::canonicalize(&self.state_dir)",
                "fs::canonicalize(self.state_dir())",
            ),
            (
                "let(instance,boot)=(self.host.instance_and_boot())",
                "let(instance,boot)=(self.host().instance_and_boot())",
            ),
            (&format!("={admission}"), &format!("=(self.{admission})")),
            (&lookup.0, &lookup.1),
            (
                "!live.sits_at(&admitted)",
                "!Resolved(live).sits_at(&admitted)",
            ),
            (
                "Restoring::of(&self.host,&admitted)",
                "Restoring::of(self,&admitted)",
            ),
            (
                "self.product_at(dir.clone(),",
                "self.binder.product_at(dir.clone(),",
            ),
        ],
    );
    assert_eq!(between(kinds, "fn released_under(", "\n    }\n"), release);
    let guard = replaced(
        between(binding, "let bdf = self.record.bdf();", "\n    }\n"),
        &[
            (
                "letbdf=self.record.bdf();",
                "let(host,bdf)=(self.local.host(),self.record.bdf());",
            ),
            ("self.host.0.pci(bdf)", "host.0.pci(bdf)"),
            (
                "self.host.0.unbind_file(bind::VFIO),self.host.0.bind_file(KERNEL_DRIVER),",
                "host.0.unbind_file(bind::VFIO),host.0.bind_file(KERNEL_DRIVER),",
            ),
            (
                "letcontrol=controls.iter().any(|file|path==file);\
                 if!(overrides||control||path.ends_with(\"\"))\
                 {letwhy=\"\";returnErr(io::Error::new(io::ErrorKind::InvalidInput,why));}\
                 if!(overrides||(control&&value==bdf)){",
                "if!(overrides||(value==bdf&&controls.iter().any(|file|path==file))){",
            ),
            (
                "letlink=self.host.0.driver_link(bdf);\
                 let(fits,on_kernel)=matchlink.as_ref().map(Option::as_deref){\
                 Some(None)=>(!self.bound.get()&&value==KERNEL_DRIVER,false),\
                 Some(Some(KERNEL_DRIVER))=>(value==saved,true),_=>(false,false),};\
                 ifoverrides&&!fits\
                 {letmutwhy=\"\";\
                 ifon_kernel&&self.bound.get(){self.kernel.write(path,saved)?;}\
                 elseiflink==Some(None)&&self.unbound.get()&&!self.bound.get()\
                 {self.kernel.write(path,KERNEL_DRIVER)?;\
                 self.kernel.write(&controls[1],bdf)?;self.bound.set(true);\
                 matchself.host.0.driver_link(bdf).flatten().as_deref()\
                 {Some(KERNEL_DRIVER)=>self.kernel.write(path,saved)?,_=>{why=\"\"}}}\
                 returnErr(io::Error::new(io::ErrorKind::InvalidData,why));}\
                 letstanding=overrides&&!self.bound.get()&&on_kernel;\
                 ifstanding&&!self.host.holds(self.record){",
                "letshown=||matchhost.0.driver_link(bdf){\
                 Some(None)=>!self.bound.get()&&value==KERNEL_DRIVER,\
                 Some(Some(driver))ifdriver==KERNEL_DRIVER=>\
                 {value==saved&&self.local.holds(self.record)}_=>false,};\
                 ifoverrides&&!shown(){",
            ),
            (
                "self.host.0.bind_file(KERNEL_DRIVER)",
                "host.0.bind_file(KERNEL_DRIVER)",
            ),
            ("ifpath==controls[0].as_path(){self.unbound.set(true);}", ""),
        ],
    );
    let ours = "let (host, bdf) = (self.local.host(), self.record.bdf());";
    assert_eq!(between(kinds, ours, "\n    }\n"), guard);
    let admitted = replaced(
        between(binding, "\nfn admitted_record(", "\n}\n"),
        &[
            ("fnadmitted_record(lock:", "fnadmitted_record(&self,lock:"),
            (
                "matchstanding(&mappings,check)",
                "matchself.stated.standing(&mappings,check)",
            ),
        ],
    );
    assert_eq!(
        between(kinds, "\n    fn admitted_record(", "\n    }\n"),
        admitted
    );
    let held = replaced(
        between(binding, "\npub(crate) fn held(", "\n}\n"),
        &[
            ("pub(crate)fnheld(lock:", "fnheld(&self,lock:"),
            (
                "standing(&mappings,check).map(Some)",
                "self.stated.standing(&mappings,check).map(Some)",
            ),
        ],
    );
    assert_eq!(between(kinds, "\n    fn held(", "\n    }\n"), held);
}

/// `Unbinding` answers each bind with `bind`'s result and records each release step that reaches the kind it wraps.
struct Unbinding<'k> {
    kind: &'k dyn Owner,
    bind: &'k dyn Fn() -> Result<Option<Recorded>, super::super::Unbound>,
    steps: std::cell::RefCell<Vec<String>>,
}

impl Reads for Unbinding<'_> {
    fn host(&self) -> &Host {
        self.kind.host()
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        self.kind.held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<super::super::Resolved, String> {
        self.kind.resolved(serial)
    }
}

impl Steps for Unbinding<'_> {
    fn attached(&self, kind: &str) -> Result<(), String> {
        self.kind.attached(kind)
    }

    fn state_dir(&self) -> &Path {
        self.kind.state_dir()
    }

    fn bind(
        &self,
        _: &str,
        _: &Manifest,
        _: bool,
    ) -> Result<Option<Recorded>, super::super::Unbound> {
        (self.bind)()
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<super::super::super::owner::Cpus>,
    ) -> Result<(OwnerLock, crate::native::Environment), super::super::super::measure::Untenured>
    {
        self.kind.bound(state, binding, boot, cpus)
    }

    fn release(&self, serial: &str, whole: Option<&Recorded>) -> Result<Recorded, String> {
        let at = whole.map_or("by serial", Recorded::bdf);
        self.steps.borrow_mut().push(format!("release {at}"));
        self.kind.release(serial, whole)
    }
}

impl Owner for Unbinding<'_> {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        self.kind.admitted(lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        self.kind.case()
    }

    fn passed(&self) -> Vec<(String, String)> {
        self.kind.passed()
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        self.kind.recorded_serial()
    }

    fn release_under(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, String> {
        self.steps.borrow_mut().push("release_under".to_owned());
        self.kind.release_under(lock, serial, whole)
    }
}

const UNRECORDED: &str = "KESTRIKE_CELL_CASE_UNRECORDED";
const UNRECORDED_ROW: &str = "KESTRIKE_CELL_CASE_UNRECORDED_ROW";

fn standing(kind: &dyn Owner) -> Recorded {
    let taken = || OwnerLock::acquire(kind.state_dir()).map_err(|_| "the owner lock".to_owned());
    let lock = freed(taken).unwrap();
    let (instance, boot) = kind.host().instance_and_boot().unwrap();
    kind.held(&lock, (&instance, &boot)).unwrap().unwrap().0
}

fn unrecorded_start(
    kind: &dyn Owner,
    base: &super::super::super::inputs::Base,
    (arm, replace): (&str, &dyn Fn() -> Recorded),
    stands: &dyn Fn(),
    replaced_at: &Path,
    ended: &Path,
) {
    use super::super::super::commands::{held_or_kept, prelaunch, released_by, settled_on};
    use super::super::super::measure::{handed_serial, held_to};
    use crate::bind::BindError;
    let answer = || {
        let replacement = replace();
        let unrestored = BindError::Unrestored(Box::new((BindError::Changed, BindError::Posture)));
        match arm {
            "refused" => Err(super::super::Unbound {
                why: unrestored.to_string(),
                unrestored: true,
                manifest: false,
            }),
            "empty" => Ok(None),
            _ => Ok(Some(replacement)),
        }
    };
    let told = Unbinding {
        kind,
        bind: &answer,
        steps: std::cell::RefCell::default(),
    };
    let taken = || OwnerLock::acquire(&base.state).map_err(|_| "the owner lock".to_owned());
    let lock = freed(taken).unwrap();
    let device = probed(base, &told, &lock).unwrap();
    assert_eq!(device.step, Binding::Bind, "a fresh bind");
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(
        &device,
        &Record::sample().manifest(),
        &told,
        lock,
        limit,
        base,
    );
    let wrote = held_to(device.step, device.bound.as_ref(), bound.as_ref().ok()).cloned();
    let read = |_: &dyn Reads, _: &str, whole: &Recorded| Some(whole.serial().to_owned());
    let unread = |_: &dyn Reads, _: &str| -> Option<String> { None };
    let handed = |serial: &str, whole: Option<&Recorded>| {
        let given = whole.map_or("no record", Recorded::bdf);
        told.steps.borrow_mut().push(format!("handed {given}"));
        let mut ticks = clock();
        let settled = settled_on(&told, serial, whole, (&mut ticks, 4), (read, unread));
        released_by(settled, &mut Vec::new())
    };
    let release = |made: Option<&Recorded>| {
        let hand = |whole: Option<&Recorded>| handed(handed_serial(&device.serial, made), whole);
        held_or_kept(made.or(wrote.as_ref()), hand)
    };
    let exit = prelaunch(bound, || Ok(()), release)
        .err()
        .map(|why| super::super::super::commands::exit_told(Err(vec![why])));
    let started = told.steps.take();
    let written = |name: &str, text: String| {
        let mut opened = std::fs::OpenOptions::new();
        let mut file = (opened.write(true).create_new(true)).open(ended.join(name));
        std::io::Write::write_all(file.as_mut().unwrap(), text.as_bytes()).unwrap();
    };
    written("started", format!("{exit:?} {started:?}"));
    if arm != "misbound" {
        stands();
        handed(&device.serial, None);
    }
    let record = mappings_path(&base.state).exists();
    let link = std::fs::read_link(replaced_at.join("driver")).ok();
    let driver = link.as_deref().and_then(Path::file_name);
    let overridden = std::fs::read_to_string(replaced_at.join("driver_override")).ok();
    let steps = told.steps.take();
    written(
        "stopped",
        format!("{steps:?} {record} {driver:?} {overridden:?}"),
    );
}

#[test]
fn a_start_that_holds_no_record_of_its_bind_releases_nothing_and_leaves_a_replacement_standing() {
    use super::super::super::commands_tests::{
        CHILD_LIMIT_S, REPLACED_AT, replaced, replacement_stands,
    };
    use super::super::super::exercise_tests::base;
    use crate::exact_child::{credited, entered, report};
    use std::time::{Duration, Instant};
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::kinds::tests::",
        "a_start_that_holds_no_record_of_its_bind_releases_nothing_and_leaves_a_replacement_standing",
    );
    let quiet = spawn_quiet();
    let row = std::env::var(UNRECORDED_ROW).ok();
    if let (Some(dir), Some(row)) = (std::env::var_os(UNRECORDED), row) {
        report(&entered(case));
        let (kind, arm) = row.split_once(' ').unwrap();
        let ended = Path::new(&dir);
        if kind == "ebs" {
            let bound = super::super::super::binding_tests::Bound::on("nvme");
            std::fs::remove_file(mappings_path(&bound.state)).unwrap();
            let (binder, base) = (bound.binder(), base(&bound.state));
            let swapped = std::cell::RefCell::new(None);
            let replace = || {
                swapped.replace(Some(replaced(&bound)));
                standing(&binder)
            };
            let stands = || replacement_stands(&bound, swapped.take().unwrap());
            let moved = bound.binder().host().sys().join("bus/pci/devices");
            let moved = moved.join(REPLACED_AT);
            return unrecorded_start(&binder, &base, (arm, &replace), &stands, &moved, ended);
        }
        let sample = Record::local();
        let cell = Planted::new(&sample, LOCAL_SERIAL, INSTANCE_STORAGE);
        let attribute = on_driver(&cell.host, BDF, "nvme");
        let (local, base) = (cell.local(nvme()), cell.inputs("nvme1n1").base());
        let replacement = changed(&sample.approved_on(&cell.host), |nvme| {
            nvme.bdf = OTHER_BDF.to_owned();
        });
        let other = cell.host.sys().join("bus/pci/devices").join(OTHER_BDF);
        let stood = || {
            let read = |path: PathBuf| std::fs::read_to_string(path).unwrap();
            let overrides = (read(attribute.clone()), read(other.join("driver_override")));
            let moved = std::fs::read_link(other.join("driver")).ok();
            (cell.record(), cell.driver(), moved, overrides)
        };
        let written = std::cell::RefCell::new(None);
        let replace = || {
            planted(
                &cell.host,
                "nvme2",
                OTHER_BDF,
                LOCAL_SERIAL,
                INSTANCE_STORAGE,
            );
            on_driver(&cell.host, OTHER_BDF, "nvme");
            stated(&cell.host, "nvme1", SPARE_SERIAL);
            replacement.write(&cell.state);
            written.replace(Some(stood()));
            standing(&local)
        };
        let stands = || assert_eq!(Some(stood()), written.take(), "the replacement stands");
        return unrecorded_start(&local, &base, (arm, &replace), &stands, &other, ended);
    }
    drop(quiet);
    assert_eq!(super::super::super::tools::children_awaited(), Ok(()));
    let held = "cell: start holds no record of its bind: it handed nothing back, and the binding stands for stop";
    for (kind, at) in [("ebs", REPLACED_AT), ("local", OTHER_BDF)] {
        for arm in ["refused", "empty", "misbound"] {
            let row = format!("{kind} {arm}");
            let scratch = Scratch::new();
            let env = [
                (UNRECORDED, scratch.path().to_str().unwrap()),
                (UNRECORDED_ROW, row.as_str()),
            ];
            let child = crate::exact_child::ExactChild::spawn(case, &env).unwrap();
            let limit = Instant::now() + Duration::from_secs(CHILD_LIMIT_S);
            let (ended, told) = child.finish_observed(limit);
            let told = told.join("\n");
            let read = |name: &str| std::fs::read_to_string(scratch.path().join(name)).ok();
            let handed = |given: &str| format!("[\"handed {given}\", \"release {at}\"]");
            let restored = "false Some(\"nvme\") Some(\"\\n\")";
            let (started, stopped) = match arm {
                "misbound" => (format!("Some(1) {}", handed(at)), format!("[] {restored}")),
                _ => (
                    "Some(1) []".to_owned(),
                    format!("{} {restored}", handed("no record")),
                ),
            };
            assert_eq!(read("started"), Some(started), "{row}: {ended:?}");
            assert!(credited(case, &ended), "{row}: {ended:?}");
            assert_eq!(read("stopped"), Some(stopped), "{row}: {told}");
            let count = |line: &str| told.lines().filter(|told| told.starts_with(line)).count();
            let words = [
                (held, arm != "misbound"),
                ("cell: bind: Unrestored(", arm == "refused"),
                ("cell: bind: no volume recorded", arm == "empty"),
            ];
            for (line, shown) in words {
                assert_eq!(count(line), usize::from(shown), "{row}: {line}: {told}");
            }
        }
    }
}

#[test]
fn a_stated_serial_of_1_to_20_printable_characters_is_admitted_beside_a_volume_id() {
    let longest = "serial-of-20-letters";
    assert_eq!(longest.len(), 20);
    for serial in [
        longest,
        "!~",
        SPARE_SERIAL,
        VOLUME_SERIAL,
        "vol0123456789abcdef01",
    ] {
        assert!(serial_admitted(serial), "{serial}");
    }
    for serial in ["", "serial-of-21-letters-", "sp ace", "a=b", "s\u{e9}rial"] {
        assert!(!serial_admitted(serial), "{serial:?}");
    }
}

/// A serial `bind::is_serial` accepts that holds bytes outside A-Z a-z 0-9 -.
const PUNCTUATED_SERIAL: &str = "SN_0.1/a";
/// A volume-form serial of 21 bytes, one past the width of a stated serial; the mappings parser reads it as the
/// serial of a volume ID.
const WIDE_SERIAL: &str = "vol0123456789abcdef01";

/// One row per device kind: the kind's word, a record `start` of that kind writes, and the serial that record names.
fn kind_rows() -> [(&'static str, Record, &'static str); 3] {
    [
        ("ebs", Record::sample(), VOLUME_SERIAL),
        ("nvme", Record::local(), LOCAL_SERIAL),
        ("hdd", Record::st1(), VOLUME_SERIAL),
    ]
}

/// `identified` publishes the identity record of `serial` for the exercise's base of `state` and returns that base.
fn identified(state: &Path, serial: &str) -> super::super::super::inputs::Base {
    use super::super::super::{record, state as files};
    let base = super::super::super::exercise_tests::base(state);
    let identity = record::identity(&base, serial, "nvme1n1");
    files::publish(state, record::IDENTITY, identity.as_bytes()).unwrap();
    base
}

/// `Exercised` is a state directory with the identity record of one serial. `read` returns the binding file's read of the mappings record with `serial_held`'s result, and requires that the two calls leave the record's bytes as they were.
struct Exercised {
    scratch: Scratch,
    base: super::super::super::inputs::Base,
}

type Read = (Result<Option<String>, String>, Result<String, String>);

impl Exercised {
    fn of(serial: &str) -> Self {
        let scratch = Scratch::new();
        let base = identified(scratch.path(), serial);
        Self { scratch, base }
    }

    fn state(&self) -> &Path {
        self.scratch.path()
    }

    fn read(&self, row: &str) -> Read {
        let path = mappings_path(self.state());
        let before = std::fs::read(&path).ok();
        let recorded = super::super::exercise_serial(self.state());
        let held = super::super::super::exercise::serial_held(self.state(), &self.base);
        assert_eq!(std::fs::read(&path).ok(), before, "{row}");
        (recorded, held)
    }
}

fn read_as(serial: &str) -> Read {
    (Ok(Some(serial.to_owned())), Ok(serial.to_owned()))
}

fn refused_as(why: &str) -> Read {
    (Err(why.to_owned()), Err(why.to_owned()))
}

/// `serial_held` is the read ahead of `fill` and `check`. It returns the identity record's serial over a record of each kind that names that serial, under the record's boot and under a well-formed boot ID of an earlier boot, and over a state directory with no record; the binding file's reader returns the record's serial in each row with a record.
#[test]
fn serial_held_reads_a_record_of_each_kind_that_names_the_identity_record_s_serial() {
    let mut read = Vec::new();
    let mut expected = Vec::new();
    for (kind, record, serial) in kind_rows() {
        let cell = Exercised::of(serial);
        let mut row = |stage: &'static str, recorded: bool| {
            read.push((kind, stage, cell.read(stage)));
            let held = Ok(serial.to_owned());
            expected.push((kind, stage, (Ok(recorded.then(|| serial.to_owned())), held)));
        };
        row("no record", false);
        record.write(cell.state());
        row("this boot", true);
        rebooted(cell.state(), EARLIER_BOOT);
        row("an earlier boot", true);
    }
    assert_eq!(read, expected);
}

/// A valid format 3 record names the serial of its volume ID: `serial_held` returns an identity record's serial that equals it and refuses another one, which a read of the record as absent would accept.
#[test]
fn serial_held_reads_the_serial_of_a_format_3_record() {
    for (identity, held) in [
        (VOLUME_SERIAL, Ok(VOLUME_SERIAL.to_owned())),
        (
            SPARE_SERIAL,
            Err("the mappings record names another device".to_owned()),
        ),
    ] {
        let cell = Exercised::of(identity);
        Record::sample().write_in_the_other_format(cell.state());
        let read = cell.read(identity);
        assert_eq!(read, (Ok(Some(VOLUME_SERIAL.to_owned())), held));
    }
}

/// A record of kind `nvme` names its stated serial as written, under any cache name: a serial with punctuation, and one that the volume ID's normal form would change. With no record, `serial_held` takes the same serials by the form `start` admits. A volume-form serial of 21 bytes is outside a stated serial's form: a record of kind `nvme` that names it is refused, and with no record it reads as before by its bytes.
#[test]
fn serial_held_reads_a_stated_nvme_serial_as_written_with_and_without_a_record() {
    for serial in [PUNCTUATED_SERIAL, "vol-0ab", "serial-of-20-letters"] {
        let cell = Exercised::of(serial);
        let absent = (Ok(None), Ok(serial.to_owned()));
        assert_eq!(cell.read("no record"), absent, "{serial}");
        Record::local()
            .restated(serial)
            .unwrap()
            .write(cell.state());
        assert_eq!(cell.read("the record"), read_as(serial), "{serial}");
    }
    let cell = Exercised::of(WIDE_SERIAL);
    let absent = (Ok(None), Ok(WIDE_SERIAL.to_owned()));
    assert_eq!(cell.read("no record"), absent);
    let wide = Record::local().restated(WIDE_SERIAL).unwrap();
    wide.write(cell.state());
    let outside = "the mappings file records a serial outside a stated serial's form";
    assert_eq!(cell.read("21 bytes"), refused_as(outside));
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let of_volume = Record::sample().swapped(WIDE_SERIAL, BDF).of_kind(kind);
        of_volume.write(cell.state());
        assert_eq!(cell.read("a volume ID"), read_as(WIDE_SERIAL), "{kind:?}");
    }
}

/// `serial_held` refuses a record of each kind that names another serial than the identity record's, that holds an ENI entry, that was bound from another driver than `nvme`, or whose stored boot ID is empty or malformed, and an entry at the record's name that is no regular file. A record of kind `ebs` or `hdd` names the serial of its volume ID, so one whose volume field is no volume ID or another volume's is refused; a record of kind `nvme` names its stated serial under any cache name.
#[test]
fn serial_held_refuses_a_record_of_each_kind_off_the_exercise_s_rule() {
    let words = |why: &str| format!("the mappings file records {why}");
    let unformed = "the mappings record: a stored boot ID that is empty or malformed";
    for (kind, record, serial) in kind_rows() {
        let cell = Exercised::of(serial);
        let state = cell.state();
        record.with_eni().write(state);
        assert_eq!(cell.read("an ENI"), refused_as(&words("an ENI")), "{kind}");
        record.with_eni().without_volume().write(state);
        let alone = cell.read("an ENI alone");
        assert_eq!(alone, refused_as(&words("an ENI")), "{kind}");
        let bare = super::super::exercised(&record.without_volume().0);
        assert_eq!(bare, Err(words("no volume")), "{kind}");
        record.restored_to("vfio-pci").write(state);
        let driver = words("another original driver than nvme");
        assert_eq!(cell.read("the driver"), refused_as(&driver), "{kind}");
        for boot in DAMAGED_BOOTS {
            record.write(state);
            rebooted(state, boot);
            assert_eq!(cell.read(boot), refused_as(unformed), "{kind}: {boot:?}");
        }
        let mut unnamed = record.clone();
        unnamed.0.nvme.as_mut().unwrap().volume = "cache-name".to_owned();
        unnamed.write(state);
        let nameless = match kind {
            "nvme" => read_as(serial),
            _ => refused_as(&words("a serial of another volume ID")),
        };
        assert_eq!(cell.read("no volume ID"), nameless, "{kind}");
        record.write(state);
        assert_eq!(cell.read("the record"), read_as(serial), "{kind}");
        let path = mappings_path(state);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let (recorded, held) = cell.read("a directory");
        assert!(recorded.is_err() && held.is_err(), "{kind}: a directory");

        let cell = Exercised::of(SPARE_SERIAL);
        record.write(cell.state());
        let other = Err("the mappings record names another device".to_owned());
        let named = (Ok(Some(serial.to_owned())), other);
        assert_eq!(cell.read("another serial"), named, "{kind}");
        let restated = record.restated(SPARE_SERIAL).unwrap();
        restated.write(cell.state());
        let restated = match kind {
            "nvme" => read_as(SPARE_SERIAL),
            _ => refused_as(&words("a serial of another volume ID")),
        };
        assert_eq!(cell.read("a restated serial"), restated, "{kind}");
    }
}

/// The `ebs` owner's preflight reads through `recorded_serial`, which admits a format 4 record of kind `ebs` alone.
#[test]
fn the_ebs_owner_s_preflight_refuses_a_record_of_kind_nvme_and_of_kind_hdd() {
    let refused = Err("the mappings file records a device of another kind".to_owned());
    for (kind, record, serial) in kind_rows() {
        let scratch = Scratch::new();
        let state = scratch.path();
        record.write(state);
        let expected = match kind {
            "ebs" => Ok(Some(serial.to_owned())),
            _ => refused.clone(),
        };
        assert_eq!(super::super::recorded_serial(state), expected, "{kind}");
        let binder = Binder::new(Host::system(), state.to_owned());
        assert_eq!(Owner::recorded_serial(&binder), expected, "{kind}");
    }
}
