use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::super::binding_tests::{BDF, EBS, on_driver, planted, rebooted, stated};
use super::super::super::commands::{Owner, Settle, owner_by, ruled_by, settle_by, stop_by};
use super::super::super::commands_tests::euid;
use super::super::super::inputs::{Inputs, Reader};
use super::super::super::measure::{
    NODE_POLL, NodeRead, Reads, Standing, Steps, Stopped, bind, concluded, custody_ended,
    device as probed, returned,
};
use super::super::super::measure_steps_tests::{freed, made_host};
use super::super::super::measure_tests::{
    clock, inputs, of_this_thread, on_two_low_cpus, provenance, variables,
};
use super::super::super::owner::{Refused, cpus_of};
use super::super::super::owner_tests::{Scratch, scripted};
use super::super::super::record::{Binding, Unjudged, ended};
use super::super::{
    Binder, HANDING, HANDOFF, Handing, Host, Manifest, OwnerLock, Record, RecordStep, Recorded,
    held, mappings_path, moved, serial_admitted, spawn_quiet,
};
use super::{Local, OWNER_CASE, SERIAL, Stated, VOLUME, owned, stopping};
use crate::bind::{DeviceKind, DeviceRequest, NvmeBinding, SysfsKernel};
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
    let released = freed(|| local.release(VOLUME_SERIAL, None, NO_WAIT));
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
        let released = freed(|| local.release(LOCAL_SERIAL, None, NO_WAIT));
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
    let released = freed(|| local.release(LOCAL_SERIAL, None, NO_WAIT));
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
    assert!(returned(&local, LOCAL_SERIAL, &bound).is_ok_and(|at| at.is_some()));
    for whole in [&elsewhere, &renumbered] {
        let admitted = local.admitted(&lock, pair, LOCAL_SERIAL, Some(whole));
        assert_eq!(admitted, Err(Refused::new("mappings-volume")));
        assert_eq!(returned(&local, LOCAL_SERIAL, whole), Ok(None));
    }
    let unstated = local.admitted(&lock, pair, SPARE_SERIAL, None);
    assert_eq!(unstated, Err(Refused::new("mappings-volume")));
    drop(lock);
    let refused = "release: the mappings file: mappings-volume".to_owned();
    for whole in [&elsewhere, &renumbered] {
        let released = freed(|| local.release(LOCAL_SERIAL, Some(whole), NO_WAIT));
        assert_eq!(released, Err(refused.clone()));
        let forward = Owner::release_under(&local, cell.lock(), LOCAL_SERIAL, Some(whole), NO_WAIT);
        assert_eq!(forward, Err(refused.clone()));
    }
    let released = freed(|| local.release(SPARE_SERIAL, None, NO_WAIT));
    assert_eq!(released, Err(refused.clone()));
    let forward = Owner::release_under(&local, cell.lock(), SPARE_SERIAL, None, NO_WAIT);
    assert_eq!(forward, Err(refused.clone()));
    assert_eq!(unmoved(), before);
    let replaced = changed(&record, |nvme| nvme.bdf = OTHER_BDF.to_owned());
    replaced.write(&cell.state);
    let before = unmoved();
    let lock = cell.lock();
    let standing = local.held(&lock, pair).unwrap().unwrap();
    assert_eq!((standing.0.bdf(), standing.1), (OTHER_BDF, true));
    drop(lock);
    let released = freed(|| local.release(LOCAL_SERIAL, Some(&bound), NO_WAIT));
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
    let released = freed(|| local.release(LOCAL_SERIAL, None, NO_WAIT));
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
    let written = (record.0.nvme.clone()).map(|nvme| Recorded(nvme, record.0.clone()));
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
            let released = handed
                .local
                .release(serial, Some(&handed.recorded), NO_WAIT);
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
    let released = freed(|| handed.local.release(serial, None, NO_WAIT)).unwrap_err();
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

    let ordered = |source: &str, from: &str, texts: &[&str]| {
        let body = &source[source.find(from).unwrap_or_else(|| panic!("{from}"))..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let places: Vec<usize> = (texts.iter())
            .map(|text| body.find(text).unwrap_or_else(|| panic!("{from}: {text}")))
            .collect();
        assert!(places.windows(2).all(|pair| pair[0] < pair[1]), "{from}");
    };
    let measure = include_str!("../measure.rs");
    ordered(
        measure,
        "\nfn measured(",
        &[
            concat!(
                "if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {\n",
                "        return usage(\"measure runs as root in the host's PID namespace\");\n",
                "    }\n",
                "    let binder = match kind_gate(var, host, &inputs.state, &workload.kind, kind) {",
            ),
            "Err(status) => return status,\n    };\n    let manifest",
            "settled(&inputs.state, 0)",
        ],
    );
    ordered(
        measure,
        "\npub(crate) fn kind_gate(",
        &[
            "kind(Binder::new(host, state.to_owned()))",
            "binder.attached(word)",
            ".map_err(|reason| usage(&reason))",
        ],
    );
    let gate = &measure[measure.find("\npub(crate) fn kind_gate(").unwrap()..];
    let gate = &gate[..gate.find("\n}\n").unwrap()];
    assert_eq!(gate.matches("publish").count(), 0, "{gate}");
    let commands = include_str!("../commands.rs");
    ordered(
        commands,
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
        commands,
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
        commands,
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

const KIND_GATE: &str = "KESTRIKE_CELL_CASE_KIND_GATE";

#[test]
fn the_measure_gate_refuses_each_word_but_the_stated_kind_s_at_exit_2_with_its_line_and_nothing_written()
 {
    use super::super::super::commands_tests::{child_of, full_device};
    use super::super::super::inputs::USAGE;
    use super::super::super::measure::{kind_gate, queued};
    use super::super::super::tools_tests::KIND_GATE_ROWS;
    use std::io::{Read, Seek};
    use std::os::unix::fs::MetadataExt;
    type Pairs = Vec<(&'static str, &'static str)>;
    let alone = |word: &str| format!("kind {word}: these entries bind nvme or hdd alone");
    let eni = "KESTRIKE_CELL_ENI: the measure command binds no ENI";
    let kinds: [(DeviceKind, Pairs, &str, &str, Pairs, &str); 2] = [
        (
            DeviceKind::Nvme,
            vec![(VOLUME, CACHE_NAME), (SERIAL, LOCAL_SERIAL)],
            "hdd",
            "kind hdd: KESTRIKE_CELL_SERIAL is stated for nvme alone",
            vec![(VOLUME, CACHE_NAME), (SERIAL, "AWS 1")],
            "KESTRIKE_CELL_SERIAL: 1 to 20 printable ASCII characters with no space and no =",
        ),
        (
            DeviceKind::Hdd,
            vec![(VOLUME, VOLUME_ID)],
            "nvme",
            "kind nvme: KESTRIKE_CELL_SERIAL is unset",
            vec![(VOLUME, "vol-xyz")],
            "KESTRIKE_CELL_VOLUME: the volume ID of an st1 volume",
        ),
    ];
    let mut rows: Vec<(DeviceKind, Pairs, &str, Option<String>)> = Vec::new();
    let with_eni = |pairs: &Pairs| (pairs.iter().copied()).chain([("ENI", "eni-0")]).collect();
    for (kind, own, other, crossed, unmade, why) in kinds {
        let word = kind.name();
        rows.extend([
            (kind, own.clone(), "ebs", Some(alone("ebs"))),
            (kind, own.clone(), other, Some(crossed.to_owned())),
            (kind, own.clone(), "made", Some(alone("made"))),
            (kind, with_eni(&own), word, Some(eni.to_owned())),
            (kind, with_eni(&unmade), "ebs", Some(eni.to_owned())),
            (kind, unmade, "ebs", Some(why.to_owned())),
            (kind, own, word, None),
        ]);
    }
    if std::env::var_os(KIND_GATE).is_some() {
        for (kind, pairs, word, refused) in &rows {
            let (record, serial, identity) = match kind {
                DeviceKind::Nvme => (Record::local(), LOCAL_SERIAL, INSTANCE_STORAGE),
                _ => (Record::st1(), VOLUME_SERIAL, EBS),
            };
            let cell = Planted::new(&record, serial, identity);
            record.write(&cell.state);
            let identity = |path: &Path| {
                let meta = std::fs::symlink_metadata(path);
                meta.map(|meta| (meta.file_type(), meta.dev(), meta.ino()))
                    .ok()
            };
            let mappings = mappings_path(&cell.state);
            let snapshot = || {
                let record = (cell.record(), identity(&mappings));
                (listing(&cell.state), identity(&cell.state), record)
            };
            let before = snapshot();
            assert!(before.2.0.is_some(), "{kind:?}: {word}: the planted record");
            let read = var(pairs);
            let calls = usize::from(!pairs.iter().any(|(name, _)| *name == "ENI"));
            let unmade = cell.state.with_file_name("unmade");
            for state in [&cell.state, &unmade] {
                let made = std::cell::Cell::new(0);
                let factory = |binder: Binder| {
                    made.set(made.get() + 1);
                    super::measuring(&read, binder)
                };
                let (gated, steps) = scripted(Vec::new(), Box::new(|_| {}), || {
                    queued(|| kind_gate(&read, cell.host.clone(), state, word, &factory))
                });
                let gated = gated.map(|binder| {
                    let host = binder.host().sys().to_owned();
                    (binder.state_dir().to_owned(), host)
                });
                let expected = match refused {
                    Some(_) => Err(2),
                    None => Ok((state.clone(), cell.host.sys().to_owned())),
                };
                let seen = (gated, made.get(), steps);
                assert_eq!(seen, (expected, calls, Vec::new()), "{kind:?}: {word}");
            }
            let absent = std::fs::symlink_metadata(&unmade).map_err(|error| error.kind());
            assert_eq!(absent.err(), Some(std::io::ErrorKind::NotFound), "{word}");
            assert_eq!(snapshot(), before, "{kind:?}: {word}");
        }
        return;
    }
    assert_eq!(super::super::super::tools::children_awaited(), Ok(()));
    let gate = |stderr: std::fs::File| {
        child_of(KIND_GATE_ROWS, |child| {
            child.env(KIND_GATE, "1").stderr(stderr);
        })
    };
    let scratch = Scratch::new();
    let mut options = std::fs::OpenOptions::new();
    let options = options.read(true).write(true).create_new(true);
    let mut said = options.open(scratch.anchored().join("said")).unwrap();
    let ended = gate(said.try_clone().unwrap());
    let refused = rows
        .iter()
        .filter_map(|(_, _, _, refused)| refused.as_ref());
    let lines: String = refused
        .map(|why| format!("measure: {why}\n{USAGE}\n").repeat(2))
        .collect();
    said.rewind().unwrap();
    let mut told = Vec::new();
    said.take(lines.len() as u64 + 1)
        .read_to_end(&mut told)
        .unwrap();
    let told = String::from_utf8_lossy(&told);
    assert_eq!((ended.success(), &*told), (true, &*lines), "{ended}");
    let unwritten = gate(full_device());
    assert!(
        unwritten.success(),
        "an error stream that takes no byte: {unwritten}"
    );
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
    let reads = ["KESTRIKE_CELL_VOLUME", "KESTRIKE_CELL_SERIAL"];
    assert_eq!(local.read_names(), reads);
    assert_eq!(st1.read_names(), reads);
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
        let unformed = "the mappings file: a stored boot ID that is empty or malformed";
        assert_eq!(held, unformed, "{boot:?}");
        assert_eq!(probed(&base, &local, &lock), Err(held), "{boot:?}");
        let admitted = local.admitted(&lock, pair, LOCAL_SERIAL, None);
        assert_eq!(admitted, Err(Refused::new("mappings")), "{boot:?}");
        drop(lock);
        let released = freed(|| local.release(LOCAL_SERIAL, None, NO_WAIT));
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
            let released = freed(|| local.release(LOCAL_SERIAL, whole, NO_WAIT));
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
                let released = freed(|| local.release(LOCAL_SERIAL, whole, NO_WAIT));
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
        let released = freed(|| local.release(LOCAL_SERIAL, Some(&recorded), NO_WAIT));
        let why = "release: the stated serial: Unverifiable(\"controllers\")";
        assert_eq!(released, Err(why.to_owned()), "{driver:?}");
        assert_eq!(stood(), unread, "{driver:?}");
        std::fs::remove_file(&class).unwrap();
        std::fs::rename(&kept, &class).unwrap();
        assert_eq!(local.resolved(LOCAL_SERIAL), Err("NotFound".to_owned()));
        let released = freed(|| local.release(LOCAL_SERIAL, Some(&recorded), NO_WAIT));
        let unfit = format!("release: override failed: {UNFIT}");
        let (reached, restored) = match driver {
            Some(_) => ("release: VfioGroup(", "(null)\n"),
            None => (unfit.as_str(), "nvme"),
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
            refused(
                "the mappings record: a stored boot ID that is empty or malformed",
                boot,
            );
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
    let damaged =
        Some("the mappings record: a stored boot ID that is empty or malformed".to_owned());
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
        let release = || {
            freed(|| {
                handed
                    .local
                    .release(LOCAL_SERIAL, Some(&handed.recorded), NO_WAIT)
            })
        };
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
        let lock = handed.cell.lock();
        let released = Owner::release_under(&over(&empty), lock, LOCAL_SERIAL, whole, NO_WAIT);
        assert_eq!(released, Err(refused.clone()));
        assert_eq!(stood(), before);
    }
    for dir in [state, &link] {
        let lock = handed.cell.lock();
        let released = Owner::release_under(&over(dir), lock, LOCAL_SERIAL, None, NO_WAIT);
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
    let unfit = format!("release: override failed: {UNFIT}");
    let unfit = unfit.as_str();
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
            unfit,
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
        handed.relinked(Some(driver));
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
        let release = || {
            freed(|| {
                handed
                    .local
                    .release(LOCAL_SERIAL, Some(&handed.recorded), NO_WAIT)
            })
        };
        let (released, _) = scripted(Vec::new(), Box::new(swap), release);
        let refused = released.expect_err(row);
        assert!(refused.starts_with(why), "{row}: {refused}");
        assert_eq!(stood(), before, "{row}");
        handed.relinked(Some("nvme"));
        drop(handed.cell.lock());
        let lock = handed.cell.lock();
        let forward = Owner::release_under(
            &handed.local,
            lock,
            LOCAL_SERIAL,
            Some(&handed.recorded),
            NO_WAIT,
        );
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
        let found = super::Restoring::of(&handed.local, &handed.recorded, SysfsKernel, NO_WAIT);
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
    let found = super::Restoring::of(&handed.local, &handed.recorded, SysfsKernel, NO_WAIT);
    let read = |path: &PathBuf| std::fs::read_to_string(path).unwrap();
    let refused = |path: &PathBuf, value: &str| found.write(path, value).map_err(|why| why.kind());
    let unshown = Err(std::io::ErrorKind::InvalidData);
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
    let address = "the write names another address than the record's";
    let file = "the write names another control file than the release's two";
    let rows = [
        (&unbind, OTHER_BDF, address),
        (&kernel_unbind, BDF, file),
        (&sibling, BDF, file),
    ];
    for (path, value, why) in rows {
        let told = found.write(path, value).unwrap_err();
        let told = (told.kind(), told.to_string());
        let named = (std::io::ErrorKind::InvalidInput, why.to_owned());
        assert_eq!(told, named, "{path:?}");
        assert!(!path.exists(), "{path:?}");
    }
    assert_eq!(refused(&unbind, BDF), Ok(()));
    assert_eq!(read(&unbind), BDF);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&driver, &link).unwrap();
    assert_eq!(refused(&handed.attribute, "\n"), Ok(()));
    assert_eq!(read(&handed.attribute), "\n");
}

/// `Moved` stands in for the kernel behind the sysfs writer, with the PCI core's two rules for a driver's control files. A write of an address to a driver's `unbind` file is refused unless that driver holds the function, and removes the function's driver link. A write to a driver's `bind` file is refused where a driver holds the function or its `driver_override` names another driver, and links the function to that driver when `binds` is set. A refused write changes no file. `log` holds every admitted write in order, as the file's last two path components and the value. A settle sleeps no time: it advances the clock by its interval plus `overshoot` and then runs `settled` with the number of settles so far. `now` adds the microseconds of `read_us`, which a case's thread raises while a read of the identity waits on it. `now` panics once one instance has given `READINGS` readings.
struct Moved<'m> {
    devices: PathBuf,
    binds: bool,
    log: std::cell::RefCell<Vec<(String, String)>>,
    settled: &'m dyn Fn(u32),
    settles: std::cell::Cell<u32>,
    opened: std::time::Instant,
    waited: std::cell::Cell<std::time::Duration>,
    overshoot: std::time::Duration,
    read_us: &'m std::sync::atomic::AtomicU64,
    readings: std::cell::Cell<u32>,
}

/// `Moved::now` panics on the 1,001st reading from the same `Moved` instance, so a stuck polling loop fails the test.
const READINGS: u32 = 1_000;

static NO_READ_TIME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl crate::bind::Kernel for Moved<'_> {
    fn write(&self, path: &Path, value: &str) -> std::io::Result<()> {
        let named = |path: &Path| Some(path.file_name()?.to_str()?.to_owned());
        let (file, driver) = (named(path), path.parent().and_then(named));
        let function = self.devices.join(value);
        let link = function.join("driver");
        let held = std::fs::read_link(&link).ok().and_then(|at| named(&at));
        let refused = || Err(std::io::Error::from_raw_os_error(libc::ENODEV));
        match file.as_deref() {
            Some("unbind") if held != driver => return refused(),
            Some("bind") => {
                let stated = std::fs::read_to_string(function.join("driver_override"));
                let stated = stated.unwrap_or_default();
                let stated = stated.trim_end_matches('\n');
                let unstated = stated.is_empty() || stated == "(null)";
                if held.is_some() || !(unstated || Some(stated) == driver.as_deref()) {
                    return refused();
                }
            }
            _ => {}
        }
        let entry = format!(
            "{}/{}",
            driver.unwrap_or_default(),
            file.unwrap_or_default()
        );
        self.log.borrow_mut().push((entry, value.to_owned()));
        SysfsKernel.write(path, value)?;
        match path.file_name().and_then(|name| name.to_str()) {
            Some("unbind") => std::fs::remove_file(link),
            Some("bind") if self.binds => std::os::unix::fs::symlink(path.parent().unwrap(), link),
            _ => Ok(()),
        }
    }

    fn start<'k>(
        &'k self,
        program: &str,
        args: &[&str],
    ) -> std::io::Result<Box<dyn crate::bind::Started + 'k>> {
        SysfsKernel.start(program, args)
    }

    fn solicit(&self, netdev: &str, hop: std::net::Ipv4Addr) -> std::io::Result<()> {
        SysfsKernel.solicit(netdev, hop)
    }

    fn settle(&self, interval: std::time::Duration) {
        self.waited
            .set(self.waited.get() + interval + self.overshoot);
        self.settles.set(self.settles.get() + 1);
        (self.settled)(self.settles.get());
    }

    fn now(&self) -> std::time::Instant {
        let readings = self.readings.get() + 1;
        self.readings.set(readings);
        assert!(
            readings <= READINGS,
            "a wait with no end: {readings} readings of the kernel's clock"
        );
        let read_us = self.read_us.load(std::sync::atomic::Ordering::SeqCst);
        self.opened + self.waited.get() + std::time::Duration::from_micros(read_us)
    }

    fn open_group(&self, path: &Path) -> std::io::Result<std::fs::File> {
        SysfsKernel.open_group(path)
    }

    fn group_status(&self, group: &std::fs::File) -> std::io::Result<u32> {
        SysfsKernel.group_status(group)
    }

    fn open_device(&self, node: &Path, claim: bool) -> std::io::Result<std::fs::File> {
        SysfsKernel.open_device(node, claim)
    }

    fn device_geometry(&self, device: &std::fs::File) -> std::io::Result<(u32, u64)> {
        SysfsKernel.device_geometry(device)
    }

    fn block_size(&self, device: &std::fs::File) -> std::io::Result<u32> {
        SysfsKernel.block_size(device)
    }

    fn set_block_size(&self, device: &std::fs::File, size: u32) -> std::io::Result<()> {
        SysfsKernel.set_block_size(device, size)
    }

    fn sync_device(&self, device: &std::fs::File) -> std::io::Result<()> {
        SysfsKernel.sync_device(device)
    }
}

impl Handed {
    /// `relinked` moves the recorded function's driver link to `driver`, or removes it for `None`.
    fn relinked(&self, driver: Option<&str>) {
        std::fs::remove_file(self.attribute.with_file_name("driver")).unwrap();
        if let Some(driver) = driver {
            on_driver(&self.cell.host, BDF, driver);
        }
    }

    fn kernel(&self, binds: bool) -> Moved<'static> {
        self.settling(binds, &|_| ())
    }

    fn settling<'m>(&self, binds: bool, settled: &'m dyn Fn(u32)) -> Moved<'m> {
        Moved {
            devices: self.cell.host.sys().join("bus/pci/devices"),
            binds,
            log: std::cell::RefCell::default(),
            settled,
            settles: std::cell::Cell::new(0),
            opened: std::time::Instant::now(),
            waited: std::cell::Cell::default(),
            overshoot: std::time::Duration::ZERO,
            read_us: &NO_READ_TIME,
            readings: std::cell::Cell::new(0),
        }
    }

    fn driver(&self) -> Option<String> {
        let name = |link: PathBuf| link.file_name()?.to_str().map(str::to_owned);
        self.cell.driver().and_then(name)
    }

    fn control(&self, file: &str) -> PathBuf {
        self.cell.host.sys().join("bus/pci/drivers").join(file)
    }

    /// `unshown` restates the controller's serial, so that the stated serial resolves nowhere.
    fn unshown(&self) {
        stated(&self.cell.host, "nvme1", SPARE_SERIAL);
    }

    /// `on_vfio` puts the recorded function on `vfio-pci` under that driver's name as its override, the state a bind leaves.
    fn on_vfio(&self) {
        self.relinked(Some("vfio-pci"));
        std::fs::write(&self.attribute, "vfio-pci").unwrap();
    }
}

/// The writes a guard forwarded to its `Moved` kernel, in order.
fn forwarded(guard: &super::Restoring<'_, Moved<'_>>) -> Vec<(String, String)> {
    guard.kernel.log.borrow().clone()
}

fn written(entries: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(entry, value): &(&str, &str)| ((*entry).to_owned(), (*value).to_owned());
    entries.iter().map(owned).collect()
}

const UNBIND: (&str, &str) = ("vfio-pci/unbind", BDF);
const BIND: (&str, &str) = ("nvme/bind", BDF);
const OVERRIDE: &str = "0000:00:1f.0/driver_override";

/// A release's caller with no time left for the wait behind the release's own bind: the release reads the identity once.
const NO_WAIT: &dyn Fn() -> Duration = &|| Duration::ZERO;
/// A release's caller with one second left when the wait behind the release's own bind opens.
const ONE_SECOND: &dyn Fn() -> Duration = &|| Duration::from_secs(1);
const UNFIT: &str = "the override does not fit the driver link of the recorded address";
const UNSHOWN: &str = "the recorded address does not show the recorded device";
const UNSHOWN_BOUND: &str = "the recorded address does not show the recorded device inside the 0 ms its caller had left behind the release's own bind, in 0 ms of waiting: the last read answered NotFound";

/// A release that starts on `vfio-pci` moves the function to the kernel driver through the guard. Behind that bind, the guard refuses every override but the admitted record's saved one, and writes the saved one ahead of the refusal while the stated serial resolves to the recorded device. Where it does not, the override keeps the kernel driver's name. The rows run over a record with no saved override and over one whose saved override is a text.
#[test]
fn an_override_refused_behind_the_guard_s_own_bind_leaves_the_saved_one_where_the_recorded_device_shows()
 {
    use crate::bind::Kernel;
    let hidden = format!("{UNFIT}; {UNSHOWN_BOUND}, and the saved override stays unwritten");
    let rows = [
        (None, "\n", true, None, "\n"),
        (None, "pci-stub", true, Some(UNFIT), "\n"),
        (None, "nvme", true, Some(UNFIT), "\n"),
        (None, "pci-stub", false, Some(hidden.as_str()), "nvme"),
        (None, "\n", false, Some(UNSHOWN_BOUND), "nvme"),
        (Some("pci-stub"), "pci-stub", true, None, "pci-stub"),
        (Some("pci-stub"), "\n", true, Some(UNFIT), "pci-stub"),
        (
            Some("pci-stub"),
            "uio_pci_generic",
            true,
            Some(UNFIT),
            "pci-stub",
        ),
    ];
    for (saved, last, shown, refusal, left) in rows {
        let row = format!("{saved:?} {last:?} {shown}");
        let handed = Handed::new();
        handed.on_vfio();
        let record = handed.cell.record();
        let mut admitted = handed.recorded.clone();
        admitted.0.original_override = saved.map(str::to_owned);
        let asked = std::cell::Cell::new(0);
        let no_wait = || {
            asked.set(asked.get() + 1);
            Duration::ZERO
        };
        let guard = super::Restoring::of(&handed.local, &admitted, handed.kernel(true), &no_wait);
        let unbind = handed.control("vfio-pci/unbind");
        guard.write(&unbind, BDF).unwrap();
        assert_eq!(handed.driver(), None, "{row}");
        guard.write(&handed.attribute, "nvme").unwrap();
        guard.write(&handed.control("nvme/bind"), BDF).unwrap();
        assert_eq!(handed.driver().as_deref(), Some("nvme"), "{row}");
        if !shown {
            handed.unshown();
        }
        let last_write = guard.write(&handed.attribute, last);
        let held = handed.device();
        assert_eq!(held.2, left, "{row}: the override behind the last write");
        let refused = last_write.map_err(|refused| (refused.kind(), refused.to_string()));
        let refusal = refusal.map(|why| (std::io::ErrorKind::InvalidData, why.to_owned()));
        assert_eq!(refused.err(), refusal, "{row}");
        assert_eq!(handed.driver().as_deref(), Some("nvme"), "{row}");
        assert!(record.is_some() && held.0 == record, "{row}");
        let mut writes = written(&[UNBIND, (OVERRIDE, "nvme"), BIND]);
        if shown {
            writes.extend(written(&[(OVERRIDE, left)]));
        }
        assert_eq!(forwarded(&guard), writes, "{row}: every forwarded write");
        let readings = u32::from(!shown);
        assert_eq!(
            asked.get(),
            readings,
            "{row}: the readings of the caller's time"
        );
    }
}

/// Behind the `vfio-pci` unbind the guard forwarded, with its own bind pending, a refused override ends with the admitted record's restore: the kernel driver's name as the override, the recorded address to the kernel driver's bind file, and the saved override once the driver link shows the kernel driver and the stated serial resolves to the recorded device. A second refused request writes no second bind. Every other refusal writes nothing.
#[test]
fn a_driver_substituted_behind_the_guard_s_own_unbind_is_refused_behind_the_admitted_record_s_restore()
 {
    use crate::bind::Kernel;
    let untaken = format!(
        "{UNFIT}; the kernel driver's bind behind the guard's unbind does not show on the driver link, and the saved override stays unwritten"
    );
    let hidden = format!("{UNFIT}; {UNSHOWN_BOUND}, and the saved override stays unwritten");
    let read = |path: &Path| std::fs::read_to_string(path).ok();
    let refused = |written: std::io::Result<()>| {
        let refused = written.unwrap_err();
        (refused.kind(), refused.to_string())
    };
    let unfit = |why: &str| (std::io::ErrorKind::InvalidData, why.to_owned());
    let rows = [
        (None, true, true, UNFIT, Some("nvme"), "\n"),
        (None, false, true, untaken.as_str(), None, "nvme"),
        (None, true, false, hidden.as_str(), Some("nvme"), "nvme"),
        (
            Some("pci-stub"),
            true,
            true,
            UNFIT,
            Some("nvme"),
            "pci-stub",
        ),
    ];
    for (saved, binds, shown, why, link, left) in rows {
        let row = format!("{saved:?} {binds} {shown}");
        let handed = Handed::new();
        handed.on_vfio();
        if !shown {
            handed.unshown();
        }
        let record = handed.cell.record();
        let mut admitted = handed.recorded.clone();
        admitted.0.original_override = saved.map(str::to_owned);
        let bind = handed.control("nvme/bind");
        let guard = super::Restoring::of(&handed.local, &admitted, handed.kernel(binds), NO_WAIT);
        let unbind = handed.control("vfio-pci/unbind");
        guard.write(&unbind, BDF).unwrap();
        let substituted = guard.write(&handed.attribute, "uio_pci_generic");
        let held = handed.device();
        assert_eq!(held.2, left, "{row}: the override behind the refusal");
        assert_eq!(read(&bind).as_deref(), Some(BDF), "{row}: the bind's write");
        assert_eq!(handed.driver().as_deref(), link, "{row}");
        assert_eq!(refused(substituted), unfit(why), "{row}");
        assert!(record.is_some() && held.0 == record, "{row}");
        let mut writes = written(&[UNBIND, (OVERRIDE, "nvme"), BIND]);
        if binds && shown {
            writes.extend(written(&[(OVERRIDE, left)]));
        }
        assert_eq!(forwarded(&guard), writes, "{row}: the restore's writes");
        let again = guard.write(&handed.attribute, "uio_pci_generic");
        let again = refused(again);
        if binds && shown {
            writes.extend(written(&[(OVERRIDE, left)]));
            assert_eq!(again, unfit(UNFIT), "{row}");
        } else if !binds {
            assert_eq!(again, unfit(UNFIT), "{row}: no second restore");
        }
        assert_eq!(again.0, std::io::ErrorKind::InvalidData, "{row}");
        assert_eq!(forwarded(&guard), writes, "{row}: no second bind");
    }

    let handed = Handed::new();
    handed.on_vfio();
    std::fs::create_dir_all(handed.control("nvme/bind")).unwrap();
    let kernel = handed.kernel(true);
    let guard = super::Restoring::of(&handed.local, &handed.recorded, kernel, NO_WAIT);
    let unbind = handed.control("vfio-pci/unbind");
    guard.write(&unbind, BDF).unwrap();
    let unbound = guard.write(&handed.attribute, "uio_pci_generic");
    let (kind, why) = refused(unbound);
    let failed = format!(
        "{UNFIT}; the guard's write of the recorded address to the kernel driver's bind file failed: "
    );
    assert_eq!(kind, std::io::ErrorKind::InvalidData);
    assert!(why.starts_with(&failed), "{why}");
    assert!(
        why.ends_with(", and the saved override stays unwritten"),
        "{why}"
    );
    let writes = written(&[UNBIND, (OVERRIDE, "nvme"), BIND]);
    assert_eq!(
        forwarded(&guard),
        writes,
        "the restore ends at its failed write"
    );
    assert_eq!(
        (handed.driver(), handed.device().2.as_str()),
        (None, "nvme")
    );

    let handed = Handed::new();
    handed.relinked(None);
    let guard = super::Restoring::of(
        &handed.local,
        &handed.recorded,
        handed.kernel(true),
        NO_WAIT,
    );
    let ahead = guard.write(&handed.attribute, "uio_pci_generic");
    assert_eq!(refused(ahead), unfit(UNFIT), "unbound ahead of the guard");
    assert_eq!(forwarded(&guard), written(&[]));
    assert_eq!(
        (handed.driver(), handed.device().2.as_str()),
        (None, "(null)\n")
    );

    let handed = Handed::new();
    handed.on_vfio();
    let guard = super::Restoring::of(
        &handed.local,
        &handed.recorded,
        handed.kernel(true),
        NO_WAIT,
    );
    let unbind = handed.control("vfio-pci/unbind");
    guard.write(&unbind, BDF).unwrap();
    std::fs::write(handed.attribute.with_file_name("driver"), "").unwrap();
    let unread = guard.write(&handed.attribute, "uio_pci_generic");
    assert_eq!(refused(unread), unfit(UNFIT), "a link that cannot be read");
    assert_eq!(forwarded(&guard), written(&[UNBIND]));
    assert_eq!(handed.device().2, "vfio-pci");
}

/// The restore behind a refused override waits for a controller that the kernel driver is still listing, as the release's last write does. With one second left, each restore writes the saved override at the third poll, and the request stays refused. With a listing that never completes it polls to the window's end, names the window and leaves the kernel driver's name as the override.
#[test]
fn the_restore_behind_a_refused_override_waits_for_a_controller_that_lists_late() {
    use crate::bind::Kernel;
    for (own_bind, completes) in [(true, true), (false, true), (true, false), (false, false)] {
        let row = format!("{own_bind} {completes}");
        let handed = Handed::new();
        handed.on_vfio();
        let late = Late::hidden(&handed);
        let record = handed.cell.record();
        let mut admitted = handed.recorded.clone();
        admitted.0.original_override = Some("pci-stub".to_owned());
        let settles = std::cell::Cell::new(0);
        let listed = |settle: u32| {
            settles.set(settle);
            if completes {
                late.step(settle);
            }
        };
        let kernel = handed.settling(true, &listed);
        let guard = super::Restoring::of(&handed.local, &admitted, kernel, ONE_SECOND);
        let unbind = handed.control("vfio-pci/unbind");
        guard.write(&unbind, BDF).unwrap();
        if own_bind {
            guard.write(&handed.attribute, "nvme").unwrap();
            guard.write(&handed.control("nvme/bind"), BDF).unwrap();
        }
        let refused = guard.write(&handed.attribute, "uio_pci_generic");
        let refused = refused.unwrap_err().to_string();
        let held = handed.device();
        let (polls, left) = match completes {
            true => (3, "pci-stub"),
            false => (20, "nvme"),
        };
        assert_eq!(settles.get(), polls, "{row}: {refused}");
        assert_eq!(held.2, left, "{row}: the override behind the refusal");
        let unlisted = format!(
            "{UNFIT}; {UNSHOWN} inside the 1000 ms its caller had left behind the release's own bind, in 1000 ms of waiting: the last read answered NotFound, and the saved override stays unwritten"
        );
        let why = match completes {
            true => UNFIT,
            false => unlisted.as_str(),
        };
        assert_eq!(refused, why, "{row}");
        assert!(record.is_some() && held.0 == record, "{row}");
        let mut writes = written(&[UNBIND, (OVERRIDE, "nvme"), BIND]);
        if completes {
            writes.extend(written(&[(OVERRIDE, "pci-stub")]));
        }
        assert_eq!(forwarded(&guard), writes, "{row}");
    }
}

/// A release's wait behind its own bind ends with the time its caller had left when the wait opened. With 200 ms left and a controller that is listed at none of those polls, the release polls four times, refuses with the 200 ms named and the 210 ms its stand-in kernel's settles took, at 10 ms over each, and keeps its record. The caller's time is read once. The next release finishes once the controller is listed.
#[test]
fn a_release_refuses_at_its_caller_s_deadline_behind_its_own_bind() {
    use super::super::super::commands::parting_end;
    use super::super::super::measure::left_of;
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    handed.relinked(None);
    let late = Late::hidden(&handed);
    let state = &handed.cell.state;
    let before = (handed.cell.record(), listing(state));
    let settles = std::cell::Cell::new(0);
    let listed = |settle: u32| {
        settles.set(settle);
        assert!(settle <= 4, "a poll behind the caller's deadline");
    };
    let asked = std::cell::Cell::new(0);
    let left = || {
        asked.set(asked.get() + 1);
        Duration::from_millis(200)
    };
    let kernel = Moved {
        overshoot: Duration::from_millis(10),
        ..handed.settling(true, &listed)
    };
    let lock = handed.cell.lock();
    let whole = Some(&handed.recorded);
    let refused = (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, &left));
    let refused = refused.unwrap_err();
    assert_eq!((settles.get(), asked.get()), (4, 1), "{refused}");
    let named = "release: override failed: the recorded address does not show the recorded device inside the 200 ms its caller had left behind the release's own bind, in 210 ms of waiting: the last read answered NotFound; device now";
    assert!(refused.starts_with(named), "{refused}");
    assert!(before.0.is_some());
    assert_eq!((handed.cell.record(), listing(state)), before);
    assert_eq!(handed.device().2, "nvme");
    (1..=3).for_each(|step| late.step(step));
    let lock = handed.cell.lock();
    let next = Owner::release_under(&handed.local, lock, LOCAL_SERIAL, whole, NO_WAIT);
    assert_eq!(next.as_ref(), Ok(&handed.recorded));

    let ms = Duration::from_millis;
    assert_eq!(left_of(Some(0), 1_000_000), ms(900));
    assert_eq!(left_of(Some(850_000), 1_000_000), ms(50));
    for reading in [Some(900_000), Some(1_000_000), Some(2_000_000), None] {
        assert_eq!(left_of(reading, 1_000_000), Duration::ZERO, "{reading:?}");
    }
    assert_eq!(parting_end(Some(5_000_000), 8), Some(8_500_000));
    assert_eq!(parting_end(None, 8), None);
    assert_eq!(parting_end(Some(u64::MAX), 8), None);
    assert_eq!(parting_end(Some(0), u64::MAX), None);
}

/// After its own bind, the release retries the identity read only if the settle returns before the deadline. If the controller appears during a settle that ends at or after the deadline, the release returns an error, preserves the record, and leaves the override set to `nvme`.
#[test]
fn a_release_admits_the_recorded_device_only_at_a_read_that_starts_inside_its_window() {
    let _quiet = spawn_quiet();
    let rows = [
        (200, 10, 3, true),
        (200, 10, 4, false),
        (200, 0, 3, true),
        (200, 0, 4, false),
        (1000, 0, 19, true),
        (1000, 0, 20, false),
    ];
    for (window, over, listed_at, admitted) in rows {
        let row = format!("{window} ms, {over} ms over, listed at settle {listed_at}");
        let handed = Handed::new();
        handed.relinked(None);
        let late = Late::hidden(&handed);
        let state = &handed.cell.state;
        let before = (handed.cell.record(), listing(state));
        let settles = std::cell::Cell::new(0);
        let listed = |settle: u32| {
            settles.set(settle);
            if settle == listed_at {
                (1..=3).for_each(|step| late.step(step));
            }
        };
        let left = || Duration::from_millis(window);
        let kernel = Moved {
            overshoot: Duration::from_millis(over),
            ..handed.settling(true, &listed)
        };
        let lock = handed.cell.lock();
        let whole = Some(&handed.recorded);
        let released = (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, &left));
        assert_eq!(settles.get(), listed_at, "{row}: {released:?}");
        if admitted {
            assert_eq!(released.as_ref(), Ok(&handed.recorded), "{row}");
            let back = handed.device();
            assert_eq!((back.0, back.2.as_str()), (None, "\n"), "{row}");
            continue;
        }
        let refused = released.unwrap_err();
        let spent = window + over;
        let named = format!(
            "release: override failed: {UNSHOWN} inside the {window} ms its caller had left behind the release's own bind, in {spent} ms of waiting: the last read answered NotFound; device now"
        );
        assert!(refused.starts_with(&named), "{row}: {refused}");
        assert!(before.0.is_some(), "{row}");
        assert_eq!((handed.cell.record(), listing(state)), before, "{row}");
        assert_eq!(handed.device().2, "nvme", "{row}");
    }
}

/// Behind its own bind the guard reads the driver link again behind each read of the identity. A link that left the kernel driver ends the wait at that poll with words of its own, whether the controller's listing completed at the same poll or is still missing, and the saved override stays unwritten with the record in place.
#[test]
fn a_release_ends_its_wait_where_the_driver_link_leaves_the_kernel_driver_behind_its_own_bind() {
    let _quiet = spawn_quiet();
    for completes in [true, false] {
        let handed = Handed::new();
        handed.relinked(None);
        let late = Late::hidden(&handed);
        let state = &handed.cell.state;
        let before = (handed.cell.record(), listing(state));
        let link = handed.attribute.with_file_name("driver");
        let settles = std::cell::Cell::new(0);
        let unlinked = |settle: u32| {
            settles.set(settle);
            assert!(settle <= 2, "a poll behind the lost link");
            if settle == 2 {
                std::fs::remove_file(&link).unwrap();
                if completes {
                    (1..=3).for_each(|step| late.step(step));
                }
            }
        };
        let kernel = handed.settling(true, &unlinked);
        let lock = handed.cell.lock();
        let whole = Some(&handed.recorded);
        let refused =
            (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, ONE_SECOND));
        let refused = refused.unwrap_err();
        assert_eq!(settles.get(), 2, "{completes}: {refused}");
        let named = "release: override failed: the driver link of the recorded address shows no kernel driver behind the identity's read; device now";
        assert!(refused.starts_with(named), "{completes}: {refused}");
        assert!(before.0.is_some());
        assert_eq!(
            (handed.cell.record(), listing(state)),
            before,
            "{completes}"
        );
        assert_eq!(handed.device().2, "nvme", "{completes}");
    }
}

/// A drop of `Freed` runs on a return and on an unwind, ahead of the scope's join. A thread that waits in its own open of the FIFO returns once the other end opens, so the join ends.
struct Freed<'f> {
    ended: &'f std::sync::atomic::AtomicBool,
    finished: &'f dyn Fn() -> bool,
    fifo: &'f Path,
    writes: bool,
}

impl Drop for Freed<'_> {
    fn drop(&mut self) {
        use std::os::unix::fs::OpenOptionsExt;
        self.ended.store(true, std::sync::atomic::Ordering::SeqCst);
        while !(self.finished)() {
            let other = std::fs::OpenOptions::new()
                .read(!self.writes)
                .write(self.writes)
                .custom_flags(libc::O_NONBLOCK)
                .open(self.fifo);
            drop(other);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

struct Held {
    attribute: PathBuf,
    fifo: PathBuf,
    plain: PathBuf,
    text: String,
}

impl Held {
    fn of(sys: &Path, attribute: PathBuf, text: &str) -> Self {
        let (fifo, plain) = (sys.join("held-attribute"), sys.join("plain-attribute"));
        super::super::super::inputs_tests::fifo(&fifo);
        Self {
            attribute,
            fifo,
            plain,
            text: text.to_owned(),
        }
    }

    fn hold(&self) {
        std::fs::write(&self.plain, &self.text).unwrap();
        std::fs::remove_file(&self.attribute).unwrap();
        std::fs::hard_link(&self.fifo, &self.attribute).unwrap();
    }

    fn answering<T>(
        &self,
        inside: impl FnOnce() -> bool + Send,
        release: impl FnOnce() -> T,
    ) -> (T, bool) {
        use std::io::Write;
        use std::sync::atomic::{AtomicBool, Ordering};
        let (ended, answered) = (AtomicBool::new(false), AtomicBool::new(false));
        let released = std::thread::scope(|scope| {
            let writer = scope.spawn(|| {
                let Ok(mut answer) = std::fs::OpenOptions::new().write(true).open(&self.fifo)
                else {
                    return;
                };
                if ended.load(Ordering::SeqCst) {
                    return;
                }
                let acted = inside();
                let placed = std::fs::rename(&self.plain, &self.attribute).is_ok();
                let written = answer.write_all(self.text.as_bytes()).is_ok();
                answered.store(acted && placed && written, Ordering::SeqCst);
            });
            let finished = || writer.is_finished();
            let _freed = Freed {
                ended: &ended,
                finished: &finished,
                fifo: &self.fifo,
                writes: false,
            };
            release()
        });
        (released, answered.load(Ordering::SeqCst))
    }
}

/// The guard checks the driver link after each identity read. The FIFO at the namespace's `size` blocks the second read until the writer supplies `late.size`. If the writer removes the link before writing, the release reports the missing kernel driver and preserves the record and the `nvme` override. If the link remains, the release returns `handed.recorded`.
#[test]
fn a_release_refuses_a_driver_link_that_leaves_the_kernel_driver_during_the_identity_s_read() {
    let _quiet = spawn_quiet();
    for loses in [true, false] {
        let handed = Handed::new();
        handed.relinked(None);
        let late = Late::hidden(&handed);
        let state = &handed.cell.state;
        let before = (handed.cell.record(), listing(state));
        let sys = handed.cell.host.sys();
        let size = sys.join("class/nvme/nvme1/nvme1n1/size");
        let held = Held::of(sys, size, &late.size);
        let link = handed.attribute.with_file_name("driver");
        let settles = std::cell::Cell::new(0);
        let listed = |settle: u32| {
            settles.set(settle);
            if settle == 1 {
                (1..=3).for_each(|step| late.step(step));
                held.hold();
            }
        };
        let lost = || !loses || std::fs::remove_file(&link).is_ok();
        let (released, answered) = held.answering(lost, || {
            let kernel = handed.settling(true, &listed);
            let lock = handed.cell.lock();
            let whole = Some(&handed.recorded);
            (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, ONE_SECOND))
        });
        assert!(
            answered,
            "{loses}: the writer answers the identity's read: {released:?}"
        );
        assert_eq!(settles.get(), 1, "{loses}: {released:?}");
        if !loses {
            assert_eq!(released.as_ref(), Ok(&handed.recorded));
            let back = handed.device();
            assert_eq!((back.0, back.2.as_str()), (None, "\n"));
            continue;
        }
        let refused = released.unwrap_err();
        let named = "release: override failed: the driver link of the recorded address shows no kernel driver behind the identity's read; device now";
        assert!(refused.starts_with(named), "{refused}");
        assert!(before.0.is_some());
        assert_eq!((handed.cell.record(), listing(state)), before);
        assert_eq!(handed.device().2, "nvme");
    }
}

/// Behind its own bind a release polls an answer that a controller the kernel driver is still listing gives: a model, a PCI pair or a serial that is unread, and a namespace attribute that its entry does not hold yet. Each row completes the listing at the first poll with one attribute missing and puts it back at the third, where the release finishes.
#[test]
fn a_release_waits_out_an_attribute_that_a_controller_still_listing_has_yet_to_show() {
    let _quiet = spawn_quiet();
    let pair = format!("bus/pci/devices/{BDF}/vendor");
    let rows = [
        ("an unread model", "class/nvme/nvme1/model"),
        ("an unread PCI pair", pair.as_str()),
        ("an unread serial", "class/nvme/nvme1/serial"),
        ("no namespace ID yet", "class/nvme/nvme1/nvme1n1/nsid"),
        ("no size yet", "class/nvme/nvme1/nvme1n1/size"),
        (
            "no block size yet",
            "class/nvme/nvme1/nvme1n1/queue/logical_block_size",
        ),
    ];
    for (row, attribute) in rows {
        let handed = Handed::new();
        handed.relinked(None);
        let late = Late::hidden(&handed);
        let sys = handed.cell.host.sys();
        let (shown, aside) = (sys.join(attribute), sys.join("aside"));
        let settles = std::cell::Cell::new(0);
        let listed = |settle: u32| {
            settles.set(settle);
            match settle {
                1 => {
                    (1..=3).for_each(|step| late.step(step));
                    std::fs::rename(&shown, &aside).unwrap();
                }
                2 => {}
                3 => std::fs::rename(&aside, &shown).unwrap(),
                _ => panic!("{row}: a poll behind the read that shows the recorded device"),
            }
        };
        let kernel = handed.settling(true, &listed);
        let lock = handed.cell.lock();
        let whole = Some(&handed.recorded);
        let released =
            (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, ONE_SECOND));
        assert_eq!(released.as_ref(), Ok(&handed.recorded), "{row}");
        assert_eq!(settles.get(), 3, "{row}: one poll for each step");
        let back = handed.device();
        assert_eq!((back.0, back.2.as_str()), (None, "\n"), "{row}");
        assert_eq!(handed.driver().as_deref(), Some("nvme"), "{row}");
    }
}

/// An answer that states what the listing holds, and that is not the recorded device, ends the wait behind the release's own bind at the read that gives it, with that answer in the refusal and no limit named. The rows: a second controller of the stated serial; a controller listing that cannot be read; a second namespace; a namespace ID, a size, a block size, a serial, a model and a PCI pair that their entries hold and that are malformed; a controller with no function link; a model and a PCI pair read as another kind's; a malformed namespace ID beside a controller at another address whose namespace has none yet; a serial outside UTF-8 beside a controller that has yet to list its own; and the stated serial at another address than the record's.
#[test]
fn a_release_ends_its_wait_at_an_answer_that_states_another_device_than_the_recorded_one() {
    let _quiet = spawn_quiet();
    type Spoil = fn(&Handed);
    const OTHER_SERIAL: &str = "AWS1F2E3D4C5B6A7982";
    fn class(handed: &Handed) -> PathBuf {
        handed.cell.host.sys().join("class/nvme/nvme1")
    }
    fn function(handed: &Handed) -> PathBuf {
        handed.cell.host.sys().join("bus/pci/devices").join(BDF)
    }
    fn elsewhere(handed: &Handed, serial: &str) {
        let pair = INSTANCE_STORAGE;
        planted(&handed.cell.host, "nvme3", "0000:00:1d.0", serial, pair);
    }
    let rows: &[(&str, bool, Spoil)] = &[
        ("Duplicate", true, |handed| elsewhere(handed, LOCAL_SERIAL)),
        ("Unverifiable(\"controllers\")", true, |handed| {
            let class = handed.cell.host.sys().join("class/nvme");
            std::fs::rename(&class, class.with_file_name("aside")).unwrap();
            std::fs::write(&class, "").unwrap();
        }),
        ("Namespaces(2)", true, |handed| {
            std::fs::create_dir(class(handed).join("nvme1n2")).unwrap();
        }),
        ("Attribute(\"nsid\")", true, |handed| {
            std::fs::write(class(handed).join("nvme1n1/nsid"), "one\n").unwrap();
        }),
        ("Attribute(\"size\")", true, |handed| {
            std::fs::write(class(handed).join("nvme1n1/size"), "many\n").unwrap();
        }),
        ("Attribute(\"queue/logical_block_size\")", true, |handed| {
            let size = class(handed).join("nvme1n1/queue/logical_block_size");
            std::fs::write(size, "wide\n").unwrap();
        }),
        ("Attribute(\"serial\")", true, |handed| {
            std::fs::write(class(handed).join("serial"), [0xff, b'\n']).unwrap();
        }),
        ("Attribute(\"device\")", true, |handed| {
            std::fs::remove_file(class(handed).join("device")).unwrap();
        }),
        ("KindModel { kind: nvme, read: None }", true, |handed| {
            std::fs::write(class(handed).join("model"), [0xff, b'\n']).unwrap();
        }),
        ("KindPci { kind: nvme, read: None }", true, |handed| {
            std::fs::write(function(handed).join("vendor"), "zz\n").unwrap();
        }),
        (
            "KindModel { kind: nvme, read: Some(\"Another model\") }",
            true,
            |handed| std::fs::write(class(handed).join("model"), "Another model\n").unwrap(),
        ),
        (
            "KindPci { kind: nvme, read: Some((4660, 52481)) }",
            true,
            |handed| std::fs::write(function(handed).join("vendor"), "0x1234\n").unwrap(),
        ),
        ("Attribute(\"nsid\")", true, |handed| {
            std::fs::write(class(handed).join("nvme1n1/nsid"), "one\n").unwrap();
            elsewhere(handed, OTHER_SERIAL);
            let unlisted = handed.cell.host.sys().join("class/nvme/nvme3/nvme3n1/nsid");
            std::fs::remove_file(unlisted).unwrap();
        }),
        ("Attribute(\"serial\")", true, |handed| {
            std::fs::write(class(handed).join("serial"), [0xff, b'\n']).unwrap();
            elsewhere(handed, OTHER_SERIAL);
            let unlisted = handed.cell.host.sys().join("class/nvme/nvme3/serial");
            std::fs::remove_file(unlisted).unwrap();
        }),
        ("another address", false, |handed| {
            elsewhere(handed, LOCAL_SERIAL)
        }),
    ];
    for &(answer, lists, spoil) in rows {
        let handed = Handed::new();
        handed.relinked(None);
        let late = Late::hidden(&handed);
        let state = &handed.cell.state;
        let before = (handed.cell.record(), listing(state));
        let settles = std::cell::Cell::new(0);
        let spoiled = |settle: u32| {
            settles.set(settle);
            assert!(settle <= 1, "a poll behind {answer}");
            if lists {
                (1..=3).for_each(|step| late.step(step));
            }
            spoil(&handed);
        };
        let kernel = handed.settling(true, &spoiled);
        let lock = handed.cell.lock();
        let whole = Some(&handed.recorded);
        let refused =
            (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, ONE_SECOND));
        let refused = refused.unwrap_err();
        assert_eq!(settles.get(), 1, "{answer}: {refused}");
        let named =
            format!("release: override failed: {UNSHOWN}: the read answered {answer}; device now");
        assert!(refused.starts_with(&named), "{answer}: {refused}");
        assert!(before.0.is_some());
        assert_eq!((handed.cell.record(), listing(state)), before, "{answer}");
        assert_eq!(handed.device().2, "nvme", "{answer}");
    }
}

/// An entry can gain an attribute between the resolver's read and the look at the listing. `sighted_by` then finds every entry holding what the first answer left unread and resolves a second time: an attribute listed in between gives the second read's answer, here the recorded device; an attribute that its entry holds and that is malformed gives the same answer twice and stays; an attribute that its entry has yet to hold is polled on one read.
#[test]
fn an_attribute_listed_between_the_identity_s_read_and_the_listing_s_look_is_read_again() {
    use super::sighted_by;
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    let sys = handed.cell.host.sys();
    let (nsid, aside) = (sys.join("class/nvme/nvme1/nvme1n1/nsid"), sys.join("aside"));
    let reads = std::cell::Cell::new(0);
    let located = || {
        reads.set(reads.get() + 1);
        handed.local.located(LOCAL_SERIAL)
    };
    let looked = |name: &str| handed.local.unlisted(name, BDF);

    std::fs::rename(&nsid, &aside).unwrap();
    let listed_between = |name: &str| {
        std::fs::rename(&aside, &nsid).unwrap();
        looked(name)
    };
    let sighted = sighted_by(&handed.recorded, located, listed_between);
    assert_eq!(sighted, Ok(()), "an attribute listed behind the first read");
    assert_eq!(reads.replace(0), 2, "the identity is read again");

    std::fs::write(&nsid, "one\n").unwrap();
    let held = sighted_by(&handed.recorded, located, looked);
    assert_eq!(held, Err(("Attribute(\"nsid\")".to_owned(), false)));
    assert_eq!(reads.replace(0), 2, "the same answer twice stays");

    std::fs::remove_file(&nsid).unwrap();
    let unlisted = sighted_by(&handed.recorded, located, looked);
    assert_eq!(unlisted, Err(("Attribute(\"nsid\")".to_owned(), true)));
    assert_eq!(
        reads.replace(0),
        1,
        "an entry without the attribute is polled"
    );
}

/// The wait `Hand::parted` gives the node's read is what the clock leaves of the parting's end behind the node's resolution. The resolution here moves the clock from 0 to 200 ms ahead of an end 20 s away and hands back a read that blocks, so the parting ends failed some 200 ms later; a wait counted from a reading ahead of the resolution would run 20 s.
#[test]
fn a_parting_hand_waits_on_its_node_read_for_what_the_clock_leaves_behind_the_resolution() {
    use super::super::super::commands::{Hand, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::state as files;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    let _quiet = spawn_quiet();
    const END: u64 = 20_000_000;
    const LEFT: Duration = Duration::from_millis(200);
    const HELD: Duration = Duration::from_secs(30);
    let handed = Handed::new();
    let state = &handed.cell.state;
    let base = handed.cell.inputs("nvme1n1").base();
    let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
    files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
    taken(state, 1, &handed.boot, false).unwrap();
    let now = AtomicU64::new(0);
    let (go, held) = mpsc::channel::<()>();
    let held = std::cell::RefCell::new(Some(held));
    let (begun, began) = mpsc::channel();
    let (returned, ended) = mpsc::channel();
    // `clock` counts its readings after the node's resolution. On the second, which `read_within` takes after the thread's start, `clock` waits up to `HELD` for the read's start signal and records whether it arrived.
    let readings = std::cell::Cell::new(None::<u32>);
    let running = std::cell::Cell::new(false);
    let clock = || {
        let behind = readings.get().map(|count| count + 1);
        readings.set(behind);
        if behind == Some(2) {
            running.set(began.recv_timeout(HELD).is_ok());
        }
        Some(now.load(Ordering::SeqCst))
    };
    let resolved_late = |_: &dyn Reads, _: &str, _: &Recorded| {
        let held = held.borrow_mut().take().expect("one read of the node");
        let (begun, returned) = (begun.clone(), returned.clone());
        now.store(
            END - u64::try_from(LEFT.as_micros()).unwrap(),
            Ordering::SeqCst,
        );
        readings.set(Some(0));
        let read: NodeRead = Box::new(move || {
            let _ = begun.send(());
            let _ = held.recv_timeout(HELD);
            let _ = returned.send(());
            Some("ok".to_owned())
        });
        Ok(Some(read))
    };
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: LOCAL_SERIAL,
        binder: &handed.local,
        early: false,
        clock: &clock,
        read: &resolved_late,
        stop_asked: &|| false,
        pause: &std::thread::sleep,
    };
    let opened = std::time::Instant::now();
    let parting = (handed.cell.lock(), Some(END));
    let parted = hand.parted(
        handed.boot.clone(),
        &handed.recorded,
        Stopped::Clean,
        parting,
    );
    let waited = opened.elapsed();
    assert!(!parted, "a read with no answer at the end");
    assert_eq!(readings.get(), Some(2), "ahead of the start and behind it");
    assert!(running.get(), "the read began ahead of the wait");
    assert!(
        waited >= LEFT && waited < Duration::from_secs(5),
        "the owner waited {waited:?} with {LEFT:?} left of its end"
    );
    assert!(ended.try_recv().is_err(), "the read is still blocked");
    go.send(()).unwrap();
    ended
        .recv_timeout(HELD)
        .expect("the read returns once let go");
}

/// A read of a block node that answers `label` at once.
fn answering(label: &'static str) -> NodeRead {
    Box::new(move || Some(label.to_owned()))
}

/// The owner's parting hand of these kinds reads the block node of the released record back ahead of a clean end. It hands the read the stated serial and the record the release returned, polls until the read answers or the parting's end, and reports a clean end only behind an answer. The first row runs the owner's own read over this tree, which holds no node under the host's device root.
#[test]
fn a_parting_hand_reports_a_clean_end_only_behind_a_read_of_the_released_record_s_block_node() {
    use super::super::super::commands::{Hand, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::measure::kernel_node;
    use super::super::super::state as files;
    let _quiet = spawn_quiet();
    const END: u64 = 60_000_000;
    const TICK: u64 = 3_000_000;
    let rows = [
        ("the owner's read", None),
        ("no answer", None),
        ("an answer", Some(3)),
    ];
    for (row, answers_at) in rows {
        let handed = Handed::new();
        assert!(handed.local.waits_behind_its_bind());
        let state = &handed.cell.state;
        let base = handed.cell.inputs("nvme1n1").base();
        let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
        files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
        taken(state, 1, &handed.boot, false).unwrap();
        let now = std::cell::Cell::new(0u64);
        let clock = || {
            now.set(now.get() + TICK);
            Some(now.get())
        };
        let asked = std::cell::RefCell::new(Vec::new());
        let scripted = |_: &dyn Reads, serial: &str, whole: &Recorded| {
            asked.borrow_mut().push((serial.to_owned(), whole.clone()));
            Ok((Some(asked.borrow().len()) == answers_at).then(|| answering("ok")))
        };
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: LOCAL_SERIAL,
            binder: &handed.local,
            early: false,
            clock: &clock,
            read: match row {
                "the owner's read" => &kernel_node,
                _ => &scripted,
            },
            stop_asked: &|| false,
            pause: &std::thread::sleep,
        };
        let parting = (handed.cell.lock(), Some(END));
        let clean = hand.parted(
            handed.boot.clone(),
            &handed.recorded,
            Stopped::Clean,
            parting,
        );
        assert_eq!(clean, answers_at.is_some(), "{row}");
        let back = handed.device();
        assert_eq!(
            (back.0, back.2.as_str()),
            (None, "\n"),
            "{row}: the release"
        );
        let asked = asked.take();
        let released = (LOCAL_SERIAL.to_owned(), handed.recorded.clone());
        assert!(
            asked.iter().all(|read| *read == released),
            "{row}: {asked:?}"
        );
        match answers_at {
            Some(at) => assert_eq!(asked.len(), at, "{row}"),
            None => assert!(now.get() >= END, "{row}: the read ran to the parting's end"),
        }
        if row == "no answer" {
            assert!(asked.len() > 1, "{row}: the read is polled");
        }
    }
}

/// After release, `Hand::parted` checks the clock again when the node read answers. It reports a clean end only if that reading precedes `END`. The clock stands at 0 until the owner's reading behind the read's answer, which gives the row's reading.
#[test]
fn a_parting_hand_reports_a_failed_end_where_the_node_read_answers_at_or_past_the_parting_s_end() {
    use super::super::super::commands::{Hand, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::state as files;
    let _quiet = spawn_quiet();
    const END: u64 = 60_000_000;
    const BEHIND_THE_READ: u32 = 7;
    let rows = [
        ("one second ahead of the end", END - 1_000_000, true),
        ("at the end", END, false),
        ("past the end", 2 * END, false),
    ];
    for (row, returns_at, clean) in rows {
        let handed = Handed::new();
        assert!(handed.local.waits_behind_its_bind());
        let state = &handed.cell.state;
        let base = handed.cell.inputs("nvme1n1").base();
        let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
        files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
        taken(state, 1, &handed.boot, false).unwrap();
        let (now, readings) = (std::cell::Cell::new(0u64), std::cell::Cell::new(0u32));
        let clock = || {
            readings.set(readings.get() + 1);
            if readings.get() == BEHIND_THE_READ {
                now.set(returns_at);
            }
            Some(now.get())
        };
        let opened = std::cell::RefCell::new(Vec::new());
        let slow = |_: &dyn Reads, _: &str, _: &Recorded| {
            opened.borrow_mut().push(now.get());
            Ok(Some(answering("ok")))
        };
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: LOCAL_SERIAL,
            binder: &handed.local,
            early: false,
            clock: &clock,
            read: &slow,
            stop_asked: &|| false,
            pause: &std::thread::sleep,
        };
        let parting = (handed.cell.lock(), Some(END));
        let parted = hand.parted(
            handed.boot.clone(),
            &handed.recorded,
            Stopped::Clean,
            parting,
        );
        let opened = opened.take();
        assert_eq!(opened.len(), 1, "{row}: the read answers once");
        assert!(opened[0] < END, "{row}: the read opens ahead of the end");
        assert_eq!(parted, clean, "{row}");
        assert_eq!(
            readings.get(),
            BEHIND_THE_READ,
            "{row}: the clock's readings"
        );
        let back = handed.device();
        assert_eq!(
            (back.0, back.2.as_str()),
            (None, "\n"),
            "{row}: the release"
        );
    }
}

/// `Hand::released` rechecks the clock after release removes the mapping record. If the clock returns `END` or `None`, `Hand::released` returns the unread-node error before reading the block node.
#[test]
fn a_parting_whose_end_passes_during_its_release_reads_no_node_behind_it() {
    use super::super::super::commands::{Hand, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::state as files;
    let _quiet = spawn_quiet();
    const END: u64 = 60_000_000;
    for unread in [false, true] {
        let handed = Handed::new();
        let state = &handed.cell.state;
        let base = handed.cell.inputs("nvme1n1").base();
        let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
        files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
        taken(state, 1, &handed.boot, false).unwrap();
        let clock = || match (handed.cell.record().is_some(), unread) {
            (true, _) => Some(0),
            (false, false) => Some(END),
            (false, true) => None,
        };
        let reads = std::cell::Cell::new(0);
        let counted = |_: &dyn Reads, _: &str, _: &Recorded| {
            reads.set(reads.get() + 1);
            Ok(Some(answering("ok")))
        };
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: LOCAL_SERIAL,
            binder: &handed.local,
            early: false,
            clock: &clock,
            read: &counted,
            stop_asked: &|| false,
            pause: &std::thread::sleep,
        };
        let released = hand.released(handed.cell.lock(), &handed.recorded, Some(END));
        let unread_node = "the block node is unread: the parting's end has passed or is unread";
        assert_eq!(released.err().as_deref(), Some(unread_node), "{unread}");
        assert_eq!(reads.get(), 0, "{unread}: no read of the node");
        let back = handed.device();
        assert_eq!((back.0, back.2.as_str()), (None, "\n"), "{unread}");
    }
}

#[test]
fn the_usage_texts_state_the_release_deadline_each_kind_holds() {
    let folded = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let shared = folded(super::USAGE);
    let (measured, exercised) = (
        folded(&super::note("measure")),
        folded(&super::note("owner")),
    );
    for case in ["owner", "start", "stop"] {
        let noted = super::note(case);
        assert!(
            noted.ends_with(&format!("\n{}", super::PARTING)),
            "{case}: {noted}"
        );
    }
    assert_eq!(
        super::note("measure"),
        super::NOTE.replace("<case>", "measure")
    );
    let own = "The owner's release of the device behind its stop has no deadline of its own";
    assert!(shared.contains(own), "{shared}");
    let read = [
        "The owner's parting behind its stop has an end one sixteenth of the limit ahead of the unit's stop timeout, counted from the owner's first reading of the stop request while it serves.",
        "The end has no time left where the owner reads the stop request first ahead of its serve or behind it, and is unread where the clock cannot be read.",
        "Behind its release the owner reads the returned block node until that end.",
        "It writes an end record of status 1 and exits 1 where that end has passed or is unread behind the release, with the block node unread, and where the read gives no answer ahead of that end, returns fewer than 4096 bytes or fails.",
        "An open or read of the block node that the kernel still holds at that end stays on a thread of its own: the owner stops waiting for it and writes an end record of status 1, and its process lasts until the kernel returns it, which can be past the unit's stop timeout, while the service manager can list the unit as failed.",
    ];
    for sentence in read {
        assert!(shared.contains(sentence), "{sentence}: {shared}");
        assert!(!exercised.contains(sentence), "{sentence}: {exercised}");
    }
    let parting = [
        "Under these two kinds the owner's release behind its stop takes the end of the parting that the shared text states: it waits for the device until 100 ms ahead of that end.",
        "The owner admits its release ahead of that end alone and refuses an answer of the release that comes at or behind it.",
        "A write of the release in flight at that end returns when the kernel returns it, which can be behind the end: the owner then writes an end record of status 1 where the write returns ahead of the unit's stop timeout, and none where the service manager ends the owner at that timeout first.",
        "Where that end has passed or is unread at the owner's check ahead of its release, the owner makes no device step, keeps the record for this entry's stop case, storage::device::spdk::hardware_tests::cell::binding::kinds::stop, writes an end record of status 1 and exits 1.",
        "Where the end passes during a release that returns its record, the record is gone and the owner writes an end record of status 1 and exits 1 with the block node unread.",
        "An owner that fails ahead of its serve hands the device back with seven sixteenths of the limit for its release's wait, or with none where the unit's stop is already requested, and reads the block node back inside one whole limit.",
    ];
    for sentence in parting {
        assert!(exercised.contains(sentence), "{sentence}: {exercised}");
        assert!(!shared.contains(sentence), "{sentence}: {shared}");
    }
    assert!(!exercised.contains("one sixteenth"), "{exercised}");
    for word in ["parting", "100 ms", "sixteenth"] {
        assert!(!measured.contains(word), "{word}: {measured}");
    }
    let binding = "KESTRIKE_CELL_SERIAL the disk's serial under nvme; unset under hdd";
    assert!(measured.contains(binding) && exercised.contains(binding));
    let case = "storage::device::spdk::hardware_tests::cell::binding::kinds::measure --nocapture";
    assert!(measured.contains(case), "{measured}");
    let shared_early = [
        "An owner that fails ahead of its serve hands the device back by the same release",
        "A release the owner left undone is the stop case's, storage::device::spdk::hardware_tests::cell::commands::stop",
    ];
    for sentence in shared_early {
        assert!(shared.contains(sentence), "{sentence}: {shared}");
    }
}

/// `settled_on` and `measure::release` give each release the remaining time minus `NODE_RESERVE`.
#[test]
fn a_stop_s_release_and_a_measure_s_release_are_asked_for_what_their_limit_leaves() {
    use super::super::super::commands::settled_on;
    use super::super::super::measure::{clock_us, release};
    let _quiet = spawn_quiet();
    let unbound = || panic!("a release binds nothing");
    let asked = |steps: Vec<String>| {
        let [step] = steps.as_slice() else {
            panic!("one release: {steps:?}");
        };
        let left = step.strip_prefix(&format!("release {BDF} with "));
        let left = left.and_then(|left| left.strip_suffix(" ms left"));
        left.and_then(|ms| ms.parse::<u64>().ok()).expect(step)
    };

    let handed = Handed::new();
    let told = Unbinding {
        kind: &handed.local,
        bind: &unbound,
        steps: std::cell::RefCell::default(),
    };
    let now = std::cell::Cell::new(0u64);
    let mut clock = || {
        now.set(now.get() + 100_000);
        Some(now.get())
    };
    let read = |_: &dyn Reads, _: &str, whole: &Recorded| Some(whole.serial().to_owned());
    let unread = |_: &dyn Reads, _: &str| -> Option<String> { panic!("a release answers") };
    let whole = Some(&handed.recorded);
    let timed: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut clock, 2_000_000);
    let settled = settled_on(&told, LOCAL_SERIAL, whole, timed, (read, unread));
    assert_eq!(settled, (LOCAL_SERIAL.to_owned(), Ok(())));
    assert_eq!(
        asked(told.steps.take()),
        1_800,
        "the settle's limit less one reading and the node's reserve"
    );

    let handed = Handed::new();
    let told = Unbinding {
        kind: &handed.local,
        bind: &unbound,
        steps: std::cell::RefCell::default(),
    };
    const LIMIT_US: u64 = 500_000;
    let opened = clock_us().unwrap();
    let released = release(LOCAL_SERIAL, Some(&handed.recorded), &told, || {
        opened + LIMIT_US
    });
    assert!(
        released.is_err(),
        "this tree holds no block node: {released:?}"
    );
    let left = asked(told.steps.take());
    assert!(
        (1..=LIMIT_US / 1_000 - 100).contains(&left),
        "the command's limit less the node's reserve and the time since: {left} ms"
    );
    assert_eq!(handed.device().0, None, "the release ran");
}

/// The `nvme/bind` FIFO lets the reader thread create the PCI function's `driver` symlink before the bind write returns. With the controller unlisted, `Steps::release` reads `left` once, waits at least 120 ms after the bind, names the 120 ms in the refusal and keeps the record. With the controller listed, `Steps::release` returns `handed.recorded` and `left` stays unread.
#[test]
fn a_release_through_the_steps_entry_waits_its_caller_s_time_behind_its_own_bind() {
    use super::super::super::inputs_tests::fifo;
    use std::sync::atomic::{AtomicBool, Ordering};
    let _quiet = spawn_quiet();
    const LEFT: Duration = Duration::from_millis(120);
    const STUCK: Duration = Duration::from_secs(20);
    for listed in [false, true] {
        let handed = Handed::new();
        let link = handed.attribute.with_file_name("driver");
        let driver = std::fs::read_link(&link).unwrap();
        handed.relinked(None);
        let late = (!listed).then(|| Late::hidden(&handed));
        let state = &handed.cell.state;
        let before = (handed.cell.record(), listing(state));
        let bind = handed.control("nvme/bind");
        let _ = std::fs::remove_file(&bind);
        fifo(&bind);
        let asked = std::cell::Cell::new(0);
        let left = || {
            asked.set(asked.get() + 1);
            LEFT
        };
        let (attribute, ended) = (handed.attribute.as_path(), AtomicBool::new(false));
        let (released, bound) = std::thread::scope(|scope| {
            let kernel = scope.spawn(|| {
                let began = std::time::Instant::now();
                while !std::fs::read_to_string(attribute).is_ok_and(|held| held == "nvme") {
                    if ended.load(Ordering::SeqCst) {
                        return None;
                    }
                    if began.elapsed() > Duration::from_secs(60) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                let linked = std::os::unix::fs::symlink(&driver, &link);
                let bound = std::fs::read_to_string(&bind).ok();
                linked.ok()?;
                let opened = std::time::Instant::now();
                // If `release` is still waiting for the hidden controller after `STUCK`, the thread lists the controller so `release` returns and the case reports the missed deadline.
                while !ended.load(Ordering::SeqCst) {
                    if opened.elapsed() > STUCK {
                        late.iter()
                            .for_each(|late| (1..=3).for_each(|step| late.step(step)));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                bound
            });
            let finished = || kernel.is_finished();
            let ending = Freed {
                ended: &ended,
                finished: &finished,
                fifo: &bind,
                writes: true,
            };
            let whole = Some(&handed.recorded);
            let released = freed(|| handed.local.release(LOCAL_SERIAL, whole, &left));
            drop(ending);
            (released, kernel.join().unwrap())
        });
        assert_eq!(
            bound.as_deref(),
            Some(BDF),
            "{listed}: the bind's write: {released:?}"
        );
        assert_eq!(handed.driver().as_deref(), Some("nvme"), "{listed}");
        if listed {
            assert_eq!(released.as_ref(), Ok(&handed.recorded));
            assert_eq!(asked.get(), 0, "no reading of its caller's time");
            let back = handed.device();
            assert_eq!((back.0, back.2.as_str()), (None, "\n"));
            continue;
        }
        let refused = released.unwrap_err();
        assert_eq!(
            asked.get(),
            1,
            "one reading of its caller's time: {refused}"
        );
        let named = format!(
            "release: override failed: {UNSHOWN} inside the 120 ms its caller had left behind the release's own bind, in "
        );
        let spent = refused.strip_prefix(&named).and_then(|rest| {
            rest.split_once(" ms of waiting: the last read answered NotFound; device now")
        });
        let spent = spent.and_then(|(ms, _)| ms.parse::<u128>().ok());
        assert!(spent.is_some_and(|ms| ms >= LEFT.as_millis()), "{refused}");
        assert!(before.0.is_some());
        assert_eq!((handed.cell.record(), listing(state)), before);
        assert_eq!(handed.device().2, "nvme");
    }
}

/// The parting's end passes between `Hand::parted`'s clock reading ahead of the release and the release's first write. `Hand::parted` returns `false`, and the record, the driver link and the override stand as they were.
#[test]
fn a_parting_whose_end_passes_during_the_release_s_preparation_writes_nothing() {
    use super::super::super::commands::{Hand, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::state as files;
    let _quiet = spawn_quiet();
    const END: u64 = 150_000;
    let handed = Handed::new();
    assert!(handed.local.waits_behind_its_bind());
    let state = &handed.cell.state;
    let base = handed.cell.inputs("nvme1n1").base();
    let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
    files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
    taken(state, 1, &handed.boot, false).unwrap();
    let now = std::cell::Cell::new(0u64);
    let clock = || {
        now.set(now.get() + 100_000);
        Some(now.get())
    };
    let read = std::cell::Cell::new(0);
    let counted = |_: &dyn Reads, _: &str, _: &Recorded| {
        read.set(read.get() + 1);
        Ok(None)
    };
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: LOCAL_SERIAL,
        binder: &handed.local,
        early: false,
        clock: &clock,
        read: &counted,
        stop_asked: &|| false,
        pause: &|_| (),
    };
    let before = (handed.device(), handed.driver());
    assert!(before.0.0.is_some(), "a record stands");
    let parting = (handed.cell.lock(), Some(END));
    let parted = hand.parted(
        handed.boot.clone(),
        &handed.recorded,
        Stopped::Clean,
        parting,
    );
    assert!(!parted, "a parting with no release");
    assert_eq!(
        now.get(),
        200_000,
        "one reading ahead of the end and one past it"
    );
    assert_eq!((handed.device(), handed.driver()), before);
    assert_eq!(read.get(), 0, "no node read behind a refused release");
    drop(handed.cell.lock());
}

/// If the caller's deadline has expired at the first write check, release preserves the device state and record. Once release starts the `vfio-pci` unbind, it sets the `nvme` override and binds `nvme` before checking again. Expiry at that check leaves `nvme` bound and the override set to `nvme`; the record retains the saved override for a retry.
#[test]
fn a_release_past_its_caller_s_end_writes_nothing_or_stops_ahead_of_the_saved_override() {
    use crate::bind::Kernel;
    let _quiet = spawn_quiet();
    let read = |path: &Path| std::fs::read_to_string(path).ok();
    let refusal = |written: std::io::Result<()>| {
        let refused = written.unwrap_err();
        (refused.kind(), refused.to_string())
    };
    for first in [false, true] {
        let asked = std::cell::Cell::new(0);
        let ahead = || {
            asked.set(asked.get() + 1);
            first && asked.get() == 1
        };

        let handed = Handed::new();
        handed.on_vfio();
        let (unbind, bind) = (
            handed.control("vfio-pci/unbind"),
            handed.control("nvme/bind"),
        );
        let kernel = handed.kernel(true);
        let guard = super::Restoring::of(&handed.local, &handed.recorded, kernel, ONE_SECOND)
            .ending(&ahead);
        let unbound = guard.write(&unbind, BDF);
        if !first {
            let ended = (std::io::ErrorKind::TimedOut, super::ENDED.to_owned());
            assert_eq!(refusal(unbound), ended);
            assert_eq!(forwarded(&guard), written(&[]), "no forwarded write");
            assert_eq!(handed.driver().as_deref(), Some("vfio-pci"));
        } else {
            unbound.unwrap();
            guard.write(&handed.attribute, "nvme").unwrap();
            guard.write(&bind, BDF).unwrap();
            assert_eq!(asked.get(), 1, "no look between the unbind and the bind");
            let saved = guard.write(&handed.attribute, "\n");
            let ended = (
                std::io::ErrorKind::InvalidData,
                super::ENDED_BOUND.to_owned(),
            );
            assert_eq!(refusal(saved), ended);
            let overrides = format!("{BDF}/driver_override");
            let writes = [
                ("vfio-pci/unbind", BDF),
                (overrides.as_str(), "nvme"),
                ("nvme/bind", BDF),
            ];
            assert_eq!(forwarded(&guard), written(&writes));
            assert_eq!(handed.driver().as_deref(), Some("nvme"));
        }
        assert_eq!(asked.get(), if first { 2 } else { 1 });

        asked.set(0);
        let handed = Handed::new();
        handed.relinked(None);
        let state = &handed.cell.state;
        let bind = handed.control("nvme/bind");
        let before = (handed.cell.record(), listing(state));
        let stood = (read(&bind), handed.device().2, handed.driver());
        assert!(before.0.is_some(), "a record stands");
        let (lock, whole) = (handed.cell.lock(), Some(&handed.recorded));
        let kernel = handed.kernel(true);
        let refused = (handed.local)
            .released_within(lock, LOCAL_SERIAL, whole, (kernel, ONE_SECOND, &ahead))
            .unwrap_err();
        assert_eq!(
            (handed.cell.record(), listing(state)),
            before,
            "{first}: {refused}"
        );
        if !first {
            assert!(refused.contains(super::ENDED), "{refused}");
            let stands = (read(&bind), handed.device().2, handed.driver());
            assert_eq!(stands, stood, "no write behind the preparation");
            continue;
        }
        assert!(refused.contains(super::ENDED_BOUND), "{refused}");
        assert_eq!(read(&bind).as_deref(), Some(BDF));
        assert_eq!(handed.device().2, "nvme", "the saved override is unwritten");
        assert_eq!(handed.driver().as_deref(), Some("nvme"));
        let lock = handed.cell.lock();
        let next = Owner::release_under(&handed.local, lock, LOCAL_SERIAL, whole, NO_WAIT);
        assert_eq!(next.as_ref(), Ok(&handed.recorded));
        let back = handed.device();
        assert_eq!((back.0, back.2.as_str()), (None, "\n"));
    }
}

/// After an override refusal, the restore checks `ahead` whether the guard or the restore bound the function. If `ahead` returns `true`, the restore writes the saved override. Otherwise, the override remains `nvme` and the error includes `ENDED_BOUND`. The record remains unchanged in both cases.
#[test]
fn a_restore_past_its_caller_s_end_leaves_the_saved_override_unwritten() {
    use crate::bind::Kernel;
    let _quiet = spawn_quiet();
    let ended = format!(
        "{UNFIT}; {}, and the saved override stays unwritten",
        super::ENDED_BOUND
    );
    for (own_bind, ends) in [(true, true), (false, true), (true, false), (false, false)] {
        let row = format!("{own_bind} {ends}");
        let asked = std::cell::Cell::new(0);
        let ahead = || {
            asked.set(asked.get() + 1);
            !ends || asked.get() == 1
        };
        let handed = Handed::new();
        handed.on_vfio();
        let record = handed.cell.record();
        let kernel = handed.kernel(true);
        let guard = super::Restoring::of(&handed.local, &handed.recorded, kernel, ONE_SECOND)
            .ending(&ahead);
        guard
            .write(&handed.control("vfio-pci/unbind"), BDF)
            .unwrap();
        if own_bind {
            guard.write(&handed.attribute, "nvme").unwrap();
            guard.write(&handed.control("nvme/bind"), BDF).unwrap();
        }
        let refused = guard.write(&handed.attribute, "uio_pci_generic");
        let refused = refused.unwrap_err();
        let (why, left) = match ends {
            true => (ended.as_str(), "nvme"),
            false => (UNFIT, "\n"),
        };
        let told = (refused.kind(), refused.to_string());
        assert_eq!(
            told,
            (std::io::ErrorKind::InvalidData, why.to_owned()),
            "{row}"
        );
        assert_eq!(
            asked.get(),
            2,
            "{row}: the first write and the saved override"
        );
        let mut writes = written(&[UNBIND, (OVERRIDE, "nvme"), BIND]);
        if !ends {
            writes.extend(written(&[(OVERRIDE, "\n")]));
        }
        assert_eq!(forwarded(&guard), writes, "{row}");
        assert_eq!(handed.device().2, left, "{row}");
        assert_eq!(handed.driver().as_deref(), Some("nvme"), "{row}");
        assert!(record.is_some() && handed.cell.record() == record, "{row}");
    }
}

/// Between node reads, `Hand::parted` pauses for the smaller of `NODE_POLL` and the time remaining until the parting deadline.
#[test]
fn a_parting_hand_pauses_no_longer_than_its_end_leaves() {
    use super::super::super::commands::{Hand, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::measure::NODE_POLL;
    use super::super::super::state as files;
    let _quiet = spawn_quiet();
    const END: u64 = 130_000;
    let handed = Handed::new();
    assert!(handed.local.waits_behind_its_bind());
    let state = &handed.cell.state;
    let base = handed.cell.inputs("nvme1n1").base();
    let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
    files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
    taken(state, 1, &handed.boot, false).unwrap();
    let now = std::cell::Cell::new(0u64);
    let clock = || {
        now.set(now.get() + 15_000);
        Some(now.get())
    };
    let paused = std::cell::RefCell::new(Vec::new());
    let pause = |length: Duration| {
        paused.borrow_mut().push((now.get(), length));
        assert!(now.get() <= 2 * END, "a pause past the parting's end");
    };
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: LOCAL_SERIAL,
        binder: &handed.local,
        early: false,
        clock: &clock,
        read: &|_: &dyn Reads, _: &str, _: &Recorded| Ok(None),
        stop_asked: &|| false,
        pause: &pause,
    };
    let parting = (handed.cell.lock(), Some(END));
    let parted = hand.parted(
        handed.boot.clone(),
        &handed.recorded,
        Stopped::Clean,
        parting,
    );
    assert!(!parted, "a node with no answer");
    let paused = paused.take();
    let left = |read: u64| NODE_POLL.min(Duration::from_micros(END.saturating_sub(read)));
    let expected: Vec<_> = (paused.iter())
        .map(|(read, _)| (*read, left(*read)))
        .collect();
    assert_eq!(paused, expected);
    let cut = |(_, length): &(u64, Duration)| !length.is_zero() && *length < NODE_POLL;
    assert!(paused.iter().any(cut), "a pause the end cut: {paused:?}");
    assert_eq!(
        paused[0].1, NODE_POLL,
        "a whole poll ahead of the end: {paused:?}"
    );
}

/// The parting hand reports a clean end only behind a read of the block node that returned one whole block. A short read and a failed read, under the labels `read_label` gives them, end the parting as a failed one behind the release, and the hand reads the node once.
#[test]
fn a_parting_hand_reports_a_failed_end_behind_a_short_or_failed_read_of_the_block_node() {
    use super::super::super::commands::{Hand, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::measure::read_label;
    use super::super::super::state as files;
    let _quiet = spawn_quiet();
    const END: u64 = 60_000_000;
    const TICK: u64 = 3_000_000;
    let failed = std::io::Error::from_raw_os_error(libc::EIO);
    let rows = [
        ("a whole block", read_label(Ok(4096)), true),
        ("a short read", read_label(Ok(512)), false),
        ("no byte", read_label(Ok(0)), false),
        ("a failed read", read_label(Err(failed)), false),
    ];
    for (row, label, clean) in rows {
        let handed = Handed::new();
        assert!(handed.local.waits_behind_its_bind());
        let state = &handed.cell.state;
        let base = handed.cell.inputs("nvme1n1").base();
        let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
        files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
        taken(state, 1, &handed.boot, false).unwrap();
        let now = std::cell::Cell::new(0u64);
        let clock = || {
            now.set(now.get() + TICK);
            Some(now.get())
        };
        let reads = std::cell::Cell::new(0);
        let labelled = |_: &dyn Reads, _: &str, _: &Recorded| {
            reads.set(reads.get() + 1);
            let label = label.clone();
            let read: NodeRead = Box::new(move || Some(label));
            Ok(Some(read))
        };
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: LOCAL_SERIAL,
            binder: &handed.local,
            early: false,
            clock: &clock,
            read: &labelled,
            stop_asked: &|| false,
            pause: &std::thread::sleep,
        };
        let parting = (handed.cell.lock(), Some(END));
        let parted = hand.parted(
            handed.boot.clone(),
            &handed.recorded,
            Stopped::Clean,
            parting,
        );
        assert_eq!(parted, clean, "{row}: a read labelled {label}");
        assert_eq!(reads.get(), 1, "{row}: one read of the node");
        assert!(now.get() < END, "{row}: the read answers ahead of the end");
        let back = handed.device();
        assert_eq!(
            (back.0, back.2.as_str()),
            (None, "\n"),
            "{row}: the release"
        );
    }
}

/// A read of the block node that is still running at the parting's end ends the parting failed at that end. The hand runs the read on a thread of its own, so the owner's thread stops waiting at the end while the read stays blocked. The read here blocks until the case lets it go, `HELD` at most.
#[test]
fn a_parting_hand_ends_failed_at_its_end_where_the_node_read_is_still_running() {
    use super::super::super::commands::{Hand, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::measure::clock_us;
    use super::super::super::state as files;
    use std::sync::mpsc;
    let _quiet = spawn_quiet();
    const SPAN: Duration = Duration::from_secs(1);
    const HELD: Duration = Duration::from_secs(10);
    let handed = Handed::new();
    assert!(handed.local.waits_behind_its_bind());
    let state = &handed.cell.state;
    let base = handed.cell.inputs("nvme1n1").base();
    let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
    files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
    taken(state, 1, &handed.boot, false).unwrap();
    let (go, held) = mpsc::channel::<()>();
    let held = std::cell::RefCell::new(Some(held));
    let (ran, began) = mpsc::channel();
    let (returned, ended) = mpsc::channel();
    // `clock` counts its readings after the node's resolution. On the second, which `read_within` takes after the thread's start, `clock` waits up to `HELD` for the read's start signal and keeps the thread id it carries.
    let readings = std::cell::Cell::new(None::<u32>);
    let reader = std::cell::Cell::new(None);
    let clock = || {
        let behind = readings.get().map(|count| count + 1);
        readings.set(behind);
        if behind == Some(2) {
            reader.set(began.recv_timeout(HELD).ok());
        }
        clock_us()
    };
    let blocking = |_: &dyn Reads, _: &str, _: &Recorded| {
        let held = held.borrow_mut().take().expect("one read of the node");
        let (ran, returned) = (ran.clone(), returned.clone());
        readings.set(Some(0));
        let read: NodeRead = Box::new(move || {
            let _ = ran.send(std::thread::current().id());
            let _ = held.recv_timeout(HELD);
            let _ = returned.send(());
            Some("ok".to_owned())
        });
        Ok(Some(read))
    };
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: LOCAL_SERIAL,
        binder: &handed.local,
        early: false,
        clock: &clock,
        read: &blocking,
        stop_asked: &|| false,
        pause: &std::thread::sleep,
    };
    let opened = std::time::Instant::now();
    let end = clock_us().unwrap() + u64::try_from(SPAN.as_micros()).unwrap();
    let parting = (handed.cell.lock(), Some(end));
    let parted = hand.parted(
        handed.boot.clone(),
        &handed.recorded,
        Stopped::Clean,
        parting,
    );
    let waited = opened.elapsed();
    assert!(!parted, "a read that is still running at the end");
    assert!(
        waited < HELD / 2,
        "the owner waited {waited:?} on a read that blocks {HELD:?}, with {SPAN:?} to its end"
    );
    assert!(clock_us().unwrap() >= end, "the wait ran to the end");
    assert_eq!(readings.get(), Some(2), "ahead of the start and behind it");
    let reader = reader.take().expect("the read began ahead of the wait");
    assert_ne!(
        reader,
        std::thread::current().id(),
        "the read ran on the owner's own thread"
    );
    assert!(
        ended.try_recv().is_err(),
        "the read was still running when the parting ended"
    );
    go.send(()).unwrap();
    ended
        .recv_timeout(HELD)
        .expect("the read returns once let go");
    let back = handed.device();
    assert_eq!((back.0, back.2.as_str()), (None, "\n"), "the release");
}

/// The owner's hand-back gives its release the span of a parting for the wait behind the release's own bind: seven sixteenths of the limit, half of it less one sixteenth. Where the unit's stop is already requested it gives no time, so the release reads the identity once.
#[test]
fn a_hand_back_gives_its_release_a_parting_s_span_and_no_time_behind_a_stop_request() {
    use super::super::super::commands::Hand;
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::state as files;
    let _quiet = spawn_quiet();
    for (asked, left) in [(false, "7000 ms"), (true, "0 ms")] {
        let handed = Handed::new();
        let state = &handed.cell.state;
        let mut base = handed.cell.inputs("nvme1n1").base();
        base.limit_s = 16;
        let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
        files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
        let unbound = || panic!("a hand-back binds nothing");
        let told = Unbinding {
            kind: &handed.local,
            bind: &unbound,
            steps: std::cell::RefCell::default(),
        };
        let now = std::cell::Cell::new(0u64);
        let clock = || {
            now.set(now.get() + 100_000);
            Some(now.get())
        };
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: LOCAL_SERIAL,
            binder: &told,
            early: false,
            clock: &clock,
            read: &|_: &dyn Reads, _: &str, _: &Recorded| Ok(Some(answering("ok"))),
            stop_asked: &|| asked,
            pause: &std::thread::sleep,
        };
        hand.back(handed.cell.lock(), Some(&handed.recorded), false);
        let steps = told.steps.take();
        assert_eq!(
            steps,
            [format!("release_under with {left} left")],
            "{asked}"
        );
        let back = handed.device();
        assert_eq!(
            (back.0, back.2.as_str()),
            (None, "\n"),
            "{asked}: the release"
        );
    }
}

/// A stop request makes `Hand::until` return `Some(0)` regardless of clock availability.
#[test]
fn a_parting_with_no_reading_of_a_requested_stop_takes_no_time() {
    use super::super::super::commands::{Hand, Parting, parting_end, taken};
    use super::super::super::exercise::{record_name, start_record};
    use super::super::super::state as files;
    let _quiet = spawn_quiet();
    let span = parting_end(Some(100_000), 16);
    let rows = [
        (true, true, Some(0), Some(0), None, 0, false),
        (true, false, Some(0), Some(0), None, 0, false),
        (false, true, span, span, Some("6700 ms"), 1, true),
        (false, true, span, Some(200_000), None, 0, false),
        (false, true, span, None, None, 0, false),
        (false, false, None, None, None, 0, false),
    ];
    for (asked, readable, end, given, left, reads, clean) in rows {
        let row = format!("asked {asked}, clock {readable}, parting until {given:?}");
        let handed = Handed::new();
        assert!(handed.local.waits_behind_its_bind());
        let state = &handed.cell.state;
        let mut base = handed.cell.inputs("nvme1n1").base();
        base.limit_s = 16;
        let start = start_record(&base, 1, &handed.boot, (1_000_000, None, None), true);
        files::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
        taken(state, 1, &handed.boot, false).unwrap();
        let unbound = || panic!("a parting binds nothing");
        let told = Unbinding {
            kind: &handed.local,
            bind: &unbound,
            steps: std::cell::RefCell::default(),
        };
        let now = std::cell::Cell::new(0u64);
        let clock = || {
            now.set(now.get() + 100_000);
            readable.then(|| now.get())
        };
        let read = std::cell::Cell::new(0);
        let counted = |_: &dyn Reads, _: &str, _: &Recorded| {
            read.set(read.get() + 1);
            Ok(Some(answering("ok")))
        };
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: LOCAL_SERIAL,
            binder: &told,
            early: false,
            clock: &clock,
            read: &counted,
            stop_asked: &|| asked,
            pause: &std::thread::sleep,
        };
        let until = hand.until(&Parting::default());
        assert_eq!(until, end, "{row}");
        assert_eq!(hand.unread(), asked.then_some(0), "{row}");
        let before = handed.device();
        assert!(before.0.is_some(), "{row}: a record stands");
        let parting = (handed.cell.lock(), given);
        let parted = hand.parted(
            handed.boot.clone(),
            &handed.recorded,
            Stopped::Clean,
            parting,
        );
        let steps = told.steps.take();
        let asked_for: Vec<String> = (left.iter())
            .map(|left| format!("release_under with {left} left"))
            .collect();
        assert_eq!(steps, asked_for, "{row}");
        assert_eq!((read.get(), parted), (reads, clean), "{row}");
        assert!(
            now.get() < 1_000_000,
            "{row}: {} readings",
            now.get() / 100_000
        );
        let back = handed.device();
        match left {
            Some(_) => assert_eq!(
                (back.0, back.2.as_str()),
                (None, "\n"),
                "{row}: the release"
            ),
            None => assert_eq!(back, before, "{row}: the record and the device stand"),
        }
        drop(handed.cell.lock());
    }
}

/// When `Hand::asked` observes a stop under an unread clock, the `Parting` retains `Some(None)` as its end, and `Hand::until` returns that end.
#[test]
fn a_stop_seen_under_an_unread_clock_keeps_its_unread_end_at_the_parting() {
    use super::super::super::commands::{Hand, Parting, parting_end};
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    let mut base = handed.cell.inputs("nvme1n1").base();
    base.limit_s = 16;
    let (now, readable) = (std::cell::Cell::new(0u64), std::cell::Cell::new(true));
    let clock = || {
        now.set(now.get() + 100_000);
        readable.get().then(|| now.get())
    };
    let stop = std::cell::Cell::new(false);
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: LOCAL_SERIAL,
        binder: &handed.local,
        early: false,
        clock: &clock,
        read: &|_: &dyn Reads, _: &str, _: &Recorded| Ok(None),
        stop_asked: &|| stop.get(),
        pause: &std::thread::sleep,
    };
    let fresh = |seen: &Parting| {
        let at = now.get() + 100_000;
        assert_eq!(
            hand.until(seen),
            parting_end(Some(at), 16),
            "a fresh window"
        );
    };

    let seen = hand.looked();
    assert_eq!(seen.get(), None, "no stop at the look");
    assert!(!hand.asked(&seen));
    assert_eq!(
        (seen.get(), now.get()),
        (None, 0),
        "no stop seen, no reading"
    );
    fresh(&seen);
    stop.set(true);
    assert_eq!(hand.until(&seen), Some(0), "a stop the serve did not read");

    let seen = hand.looked();
    assert_eq!(seen.get(), Some(Some(0)), "a stop that stands at the look");
    assert!(hand.asked(&seen));
    assert_eq!(hand.until(&seen), Some(0));

    stop.set(false);
    let seen = hand.looked();
    stop.set(true);
    readable.set(false);
    assert!(hand.asked(&seen));
    assert_eq!(seen.get(), Some(None), "a stop seen with an unread end");
    readable.set(true);
    assert!(hand.asked(&seen));
    assert_eq!(seen.get(), Some(None), "a later reading opens no window");
    assert_eq!(
        hand.until(&seen),
        None,
        "the unread end stands at the parting"
    );

    stop.set(false);
    let seen = hand.looked();
    stop.set(true);
    let first = now.get() + 100_000;
    assert!(hand.asked(&seen) && hand.asked(&seen));
    let end = parting_end(Some(first), 16);
    assert_eq!(seen.get(), Some(end), "the first reading of the stop");
    let read = now.get();
    assert_eq!((hand.until(&seen), now.get()), (end, read));
}

/// A handoff copy replaced with another saved override, on a function with no driver, takes the release through its own kernel-driver bind to a refusal at the copy's override. The function ends on the kernel driver under the admitted record's saved override, the record stands, and the next release removes it.
#[test]
fn a_handoff_copy_with_another_override_behind_the_release_s_own_bind_ends_under_the_admitted_one()
{
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    handed.relinked(None);
    let (state, host) = (&handed.cell.state, &handed.cell.host);
    let aside = state.with_file_name("aside");
    std::fs::create_dir(&aside).unwrap();
    let altered = changed(&Record::local().approved_on(host), |nvme| {
        nvme.original_override = Some("pci-stub".to_owned());
    });
    altered.write(&aside);
    let (staged, copy) = (mappings_path(&aside), mappings_path(&state.join(HANDOFF)));
    let before = (handed.cell.record(), listing(state));
    let mut pending = true;
    let swap = move |step: RecordStep| {
        if pending && step == RecordStep::DirectorySync && copy.exists() {
            std::fs::rename(&staged, &copy).unwrap();
            pending = false;
        }
    };
    let release = || {
        let (lock, kernel) = (handed.cell.lock(), handed.kernel(true));
        (handed.local).released_through(
            lock,
            LOCAL_SERIAL,
            Some(&handed.recorded),
            (kernel, NO_WAIT),
        )
    };
    let (released, _) = scripted(Vec::new(), Box::new(swap), release);
    let refused = released.unwrap_err();
    assert_eq!(handed.device().2, "\n", "the override behind the refusal");
    assert_eq!(handed.driver().as_deref(), Some("nvme"));
    let unfit = format!("release: override failed: {UNFIT}");
    assert!(refused.starts_with(&unfit), "{refused}");
    assert!(before.0.is_some());
    assert_eq!((handed.cell.record(), listing(state)), before);
    let lock = handed.cell.lock();
    let next = Owner::release_under(
        &handed.local,
        lock,
        LOCAL_SERIAL,
        Some(&handed.recorded),
        NO_WAIT,
    );
    assert_eq!(next.as_ref(), Ok(&handed.recorded));
    assert_eq!(
        (handed.cell.record(), handed.device().2.as_str()),
        (None, "\n")
    );
}

/// `Late` is a controller that the kernel driver lists in three steps behind its bind: the class entry with no namespace, the namespace with another size, and the recorded size.
struct Late {
    entry: PathBuf,
    kept: PathBuf,
    size: String,
}

impl Late {
    /// `hidden` removes the controller's class entry, the state of a function that no driver holds.
    fn hidden(handed: &Handed) -> Self {
        let sys = handed.cell.host.sys();
        let entry = sys.join("class/nvme/nvme1");
        let kept = sys.join("kept");
        std::fs::create_dir(&kept).unwrap();
        let size = std::fs::read_to_string(entry.join("nvme1n1/size")).unwrap();
        std::fs::rename(entry.join("nvme1n1"), kept.join("nvme1n1")).unwrap();
        std::fs::rename(&entry, kept.join("nvme1")).unwrap();
        let unlisted = handed.local.resolved(LOCAL_SERIAL);
        assert_eq!(unlisted, Err("NotFound".to_owned()));
        Self { entry, kept, size }
    }

    fn step(&self, step: u32) {
        let namespace = self.entry.join("nvme1n1");
        match step {
            1 => std::fs::rename(self.kept.join("nvme1"), &self.entry).unwrap(),
            2 => {
                std::fs::write(self.kept.join("nvme1n1/size"), "8\n").unwrap();
                std::fs::rename(self.kept.join("nvme1n1"), namespace).unwrap();
            }
            3 => std::fs::write(namespace.join("size"), &self.size).unwrap(),
            _ => panic!("a settle behind the read that shows the recorded device"),
        }
    }
}

/// The kernel driver lists a controller and its namespace behind the return of the bind's write. A release that bound the function itself asks the identity again at each poll, and finishes at the first read that shows the recorded device.
#[test]
fn a_release_finishes_where_the_recorded_device_shows_inside_the_limit_behind_its_own_bind() {
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    handed.relinked(None);
    let late = Late::hidden(&handed);
    let settles = std::cell::Cell::new(0);
    let listed = |settle: u32| {
        settles.set(settle);
        late.step(settle);
    };
    let kernel = handed.settling(true, &listed);
    let lock = handed.cell.lock();
    let whole = Some(&handed.recorded);
    let released = (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, ONE_SECOND));
    assert_eq!(released.as_ref(), Ok(&handed.recorded));
    assert_eq!(settles.get(), 3, "one poll for each step of the listing");
    let back = handed.device();
    assert_eq!((back.0, back.2.as_str()), (None, "\n"));
    assert_eq!(handed.driver().as_deref(), Some("nvme"));
}

#[test]
fn a_retry_read_that_answers_another_device_at_its_window_s_end_names_the_window() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let _quiet = spawn_quiet();
    const WINDOW: Duration = Duration::from_millis(200);
    let named = "release: override failed: the recorded address does not show the recorded device inside the 200 ms its caller had left behind the release's own bind, in 200 ms of waiting: the last read answered Duplicate; device now";
    let inside = "release: override failed: the recorded address does not show the recorded device: the read answered Duplicate; device now";
    let rows = [
        ("a retry that ends at 200 ms", 10_000, named),
        ("a retry that ends at 199 ms", 9_000, inside),
    ];
    for (row, read_us, words) in rows {
        let handed = Handed::new();
        handed.relinked(None);
        let late = Late::hidden(&handed);
        let before = (handed.cell.record(), listing(&handed.cell.state));
        let sys = handed.cell.host.sys();
        let serial = sys.join("class/nvme/nvme3/serial");
        let held = Held::of(sys, serial, &format!("{LOCAL_SERIAL:<20}\n"));
        let settles = std::cell::Cell::new(0);
        let listed = |settle: u32| {
            settles.set(settle);
            if settle == 2 {
                (1..=3).for_each(|step| late.step(step));
                let pair = INSTANCE_STORAGE;
                planted(
                    &handed.cell.host,
                    "nvme3",
                    "0000:00:1d.0",
                    LOCAL_SERIAL,
                    pair,
                );
                held.hold();
            }
        };
        let in_read = AtomicU64::new(0);
        let moved = || in_read.fetch_add(read_us, Ordering::SeqCst) == 0;
        let (released, answered) = held.answering(moved, || {
            let kernel = Moved {
                overshoot: Duration::from_millis(45),
                read_us: &in_read,
                ..handed.settling(true, &listed)
            };
            let lock = handed.cell.lock();
            let whole = Some(&handed.recorded);
            let window = || WINDOW;
            (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, &window))
        });
        assert!(
            answered,
            "{row}: the clock moves inside the read: {released:?}"
        );
        let refused = released.unwrap_err();
        assert_eq!(settles.get(), 2, "{row}: {refused}");
        assert!(refused.starts_with(words), "{row}: {refused}");
        let after = (handed.cell.record(), listing(&handed.cell.state));
        assert_eq!(after, before, "{row}");
        assert_eq!(handed.device().2, "nvme", "{row}");
    }
}

#[test]
fn a_retry_read_that_shows_the_device_at_its_window_s_end_is_refused_behind_the_release_s_own_bind()
{
    use std::sync::atomic::{AtomicU64, Ordering};
    let _quiet = spawn_quiet();
    const WINDOW: Duration = Duration::from_millis(200);
    let late_words = "release: override failed: the recorded address does not show the recorded device inside the 200 ms its caller had left behind the release's own bind, in 200 ms of waiting: the read that showed the recorded device returned at or past the window's end; device now";
    let rows = [
        ("a retry that ends at 200 ms", 10_000, false),
        ("a retry that ends at 199 ms", 9_000, true),
    ];
    for (row, read_us, admitted) in rows {
        let handed = Handed::new();
        handed.relinked(None);
        let late = Late::hidden(&handed);
        let before = (handed.cell.record(), listing(&handed.cell.state));
        let sys = handed.cell.host.sys();
        let size = sys.join("class/nvme/nvme1/nvme1n1/size");
        let held = Held::of(sys, size, &late.size);
        let settles = std::cell::Cell::new(0);
        let listed = |settle: u32| {
            settles.set(settle);
            if settle == 2 {
                (1..=3).for_each(|step| late.step(step));
                held.hold();
            }
        };
        let in_read = AtomicU64::new(0);
        let moved = || in_read.fetch_add(read_us, Ordering::SeqCst) == 0;
        let (released, answered) = held.answering(moved, || {
            let kernel = Moved {
                overshoot: Duration::from_millis(45),
                read_us: &in_read,
                ..handed.settling(true, &listed)
            };
            let lock = handed.cell.lock();
            let whole = Some(&handed.recorded);
            let window = || WINDOW;
            (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, &window))
        });
        assert!(
            answered,
            "{row}: the clock moves inside the read: {released:?}"
        );
        assert_eq!(settles.get(), 2, "{row}: {released:?}");
        match admitted {
            true => {
                assert_eq!(released.as_ref(), Ok(&handed.recorded), "{row}");
                assert_eq!(handed.device().2, "\n", "{row}");
            }
            false => {
                let refused = released.unwrap_err();
                assert!(refused.starts_with(late_words), "{row}: {refused}");
                let after = (handed.cell.record(), listing(&handed.cell.state));
                assert_eq!(after, before, "{row}");
                assert_eq!(handed.device().2, "nvme", "{row}");
            }
        }
    }
}

/// A release whose window passes with the recorded device not shown refuses at the override behind its own bind. The refusal names the limit, the record and the state directory stand, and the function stays on the kernel driver under that driver's name. The next release finds the function on the kernel driver, reads the identity once, and finishes when the device shows.
#[test]
fn a_release_refuses_with_its_record_where_the_recorded_device_shows_at_no_poll_of_its_limit() {
    let _quiet = spawn_quiet();
    let named = "release: override failed: the recorded address does not show the recorded device inside the 1000 ms its caller had left behind the release's own bind, in 1000 ms of waiting: the last read answered";
    let answers = ["NotFound", "Namespaces(0)", "another namespace or geometry"];
    let polls = Duration::from_secs(1).as_millis() / NODE_POLL.as_millis();
    let refused_behind = |listed: u32| {
        let handed = Handed::new();
        handed.relinked(None);
        let late = Late::hidden(&handed);
        let before = (handed.cell.record(), listing(&handed.cell.state));
        let settles = std::cell::Cell::new(0);
        let polled = |settle: u32| {
            settles.set(settle);
            if settle == 1 {
                (1..=listed).for_each(|step| late.step(step));
            }
        };
        let kernel = handed.settling(true, &polled);
        let lock = handed.cell.lock();
        let whole = Some(&handed.recorded);
        let refused =
            (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, ONE_SECOND));
        let refused = refused.unwrap_err();
        assert_eq!(u128::from(settles.get()), polls, "{listed}: {refused}");
        let named = format!("{named} {}; device now", answers[listed as usize]);
        assert!(refused.starts_with(&named), "{listed}: {refused}");
        assert!(before.0.is_some());
        let after = (handed.cell.record(), listing(&handed.cell.state));
        assert_eq!(after, before, "{listed}");
        assert_eq!(handed.device().2, "nvme", "{listed}");
        assert_eq!(handed.driver().as_deref(), Some("nvme"), "{listed}");
        (handed, late, before)
    };
    refused_behind(1);
    refused_behind(2);
    let (handed, late, before) = refused_behind(0);
    let whole = Some(&handed.recorded);
    let unsettled = |_: u32| panic!("a poll for a function found on the kernel driver");
    let asked = std::cell::Cell::new(0);
    let left = || {
        asked.set(asked.get() + 1);
        Duration::from_secs(1)
    };
    let lock = handed.cell.lock();
    let kernel = handed.settling(true, &unsettled);
    let found = (handed.local).released_through(lock, LOCAL_SERIAL, whole, (kernel, &left));
    let found = found.unwrap_err();
    assert_eq!(asked.get(), 0, "no reading of the caller's time: {found}");
    let single =
        format!("release: override failed: {UNSHOWN}: the read answered NotFound; device now");
    assert!(found.starts_with(&single), "{found}");
    let after = (handed.cell.record(), listing(&handed.cell.state));
    assert_eq!(after, before);
    (1..=3).for_each(|step| late.step(step));
    let lock = handed.cell.lock();
    let next = Owner::release_under(&handed.local, lock, LOCAL_SERIAL, whole, NO_WAIT);
    assert_eq!(next.as_ref(), Ok(&handed.recorded));
    let back = handed.device();
    assert_eq!((back.0, back.2.as_str()), (None, "\n"));
}

/// A record whose saved override is a text is released with that text as the function's override, and the guard over that record passes no other value for a function on the kernel driver.
#[test]
fn a_release_writes_the_admitted_record_s_saved_override_and_its_guard_passes_no_other_value() {
    use crate::bind::Kernel;
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    let saved = changed(&Record::local().approved_on(&handed.cell.host), |nvme| {
        nvme.original_override = Some("pci-stub".to_owned());
    });
    saved.write(&handed.cell.state);
    let lock = handed.cell.lock();
    let (saved, current) = (handed.local).held(&lock, saved.pair()).unwrap().unwrap();
    assert!(current && saved != handed.recorded);
    drop(lock);
    let guard = super::Restoring::of(&handed.local, &saved, SysfsKernel, NO_WAIT);
    for value in ["\n", "nvme", "pci-stubs"] {
        let refused = guard.write(&handed.attribute, value).unwrap_err();
        assert_eq!(refused.to_string(), UNFIT, "{value:?}");
        assert_eq!(handed.device().2, "(null)\n", "{value:?}");
    }
    let released = freed(|| handed.local.release(LOCAL_SERIAL, None, NO_WAIT));
    assert_eq!(released.as_ref(), Ok(&saved));
    let back = handed.device();
    assert_eq!((back.0, back.2.as_str()), (None, "pci-stub"));
}

#[test]
fn a_local_release_stays_in_the_handoff_it_created_when_a_link_takes_the_name() {
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    let state = handed.cell.state.clone();
    let scratch = state.parent().unwrap().to_owned();
    let handoff = state.join(HANDOFF);
    let (aside, created) = (scratch.join("aside"), scratch.join("created"));
    std::fs::create_dir(&aside).unwrap();
    std::fs::write(aside.join("mappings"), "kept").unwrap();
    let (name, target, moved_to) = (handoff.clone(), aside.clone(), created.clone());
    HANDING.set(Some(Box::new(move |reached| {
        if reached == Handing::Held && !moved_to.exists() {
            std::fs::rename(&name, &moved_to).unwrap();
            std::os::unix::fs::symlink(&target, &name).unwrap();
        }
    })));
    let released = freed(|| handed.local.release(LOCAL_SERIAL, None, NO_WAIT));
    HANDING.set(None);
    let left = "release: the handoff directory behind the product's release: AlreadyExists";
    assert_eq!(released, Err(left.to_owned()));
    assert!(std::fs::symlink_metadata(&handoff).unwrap().is_symlink());
    assert_eq!(std::fs::read(aside.join("mappings")).unwrap(), b"kept");
    assert_eq!(listing(&aside), [std::ffi::OsString::from("mappings")]);
    assert_eq!(listing(&created), Vec::<std::ffi::OsString>::new());
    assert_eq!(handed.cell.record(), None);
    drop(handed.cell.lock());
}

/// The read ahead of the owner's serve and of stop's first unit stop needs the host's instance: with that identity unread it refuses a record it would otherwise admit and leaves the record's bytes in place.
#[test]
fn the_unlocked_read_refuses_a_record_where_the_host_s_identity_is_unread() {
    let handed = Handed::new();
    let before = handed.cell.record();
    let read = || handed.local.recorded_serial();
    assert_eq!(read(), Ok(Some(LOCAL_SERIAL.to_owned())));
    let identity = handed.cell.host.sys().join("devices/virtual/dmi/id");
    std::fs::remove_file(identity.join("board_asset_tag")).unwrap();
    assert_eq!(read(), Err("the host's identity".to_owned()));
    assert!(before.is_some() && handed.cell.record() == before);
}

/// A driver link that cannot be read ends a release at the product's check of the recorded function, ahead of the guard's first write: the record, the state directory and the override stand.
#[test]
fn a_release_over_a_driver_link_that_cannot_be_read_is_refused_with_nothing_written() {
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    handed.relinked(None);
    std::fs::write(handed.attribute.with_file_name("driver"), "").unwrap();
    let before = (handed.device(), listing(&handed.cell.state));
    let refused = freed(|| {
        handed
            .local
            .release(LOCAL_SERIAL, Some(&handed.recorded), NO_WAIT)
    });
    let refused = refused.unwrap_err();
    assert!(refused.starts_with("release: NotRecorded("), "{refused}");
    assert_eq!((handed.device(), listing(&handed.cell.state)), before);
    assert!(!handed.control("nvme/bind").exists());
}

/// A release admits the standing record against the whole record its caller read. A record replaced behind that read that differs in the manifest's patch label alone is refused at the admission, ahead of the handoff copy and of every write, and stands byte for byte. A release against the replacement as its caller reads it finishes.
#[test]
fn a_record_replaced_in_its_manifest_alone_behind_the_caller_s_read_is_refused_at_the_admission() {
    use super::super::super::binding_tests::restated;
    let _quiet = spawn_quiet();
    let handed = Handed::new();
    let state = &handed.cell.state;
    restated(&mappings_path(state), "wc.patch", "wc-2");
    let before = (handed.device(), listing(state));
    let whole = Some(&handed.recorded);
    let released = freed(|| handed.local.release(LOCAL_SERIAL, whole, NO_WAIT));
    let refused = "release: the mappings file: mappings-volume".to_owned();
    assert_eq!(released, Err(refused.clone()));
    let lock = handed.cell.lock();
    let forward = Owner::release_under(&handed.local, lock, LOCAL_SERIAL, whole, NO_WAIT);
    assert_eq!(forward, Err(refused));
    assert_eq!((handed.device(), listing(state)), before);
    let lock = handed.cell.lock();
    let pair = (super::super::INSTANCE, handed.boot.as_str());
    let (replacement, current) = handed.local.held(&lock, pair).unwrap().unwrap();
    assert!(current && replacement != handed.recorded);
    assert_eq!(
        replacement.0, handed.recorded.0,
        "the volume section is the same"
    );
    drop(lock);
    let released = freed(|| {
        handed
            .local
            .release(LOCAL_SERIAL, Some(&replacement), NO_WAIT)
    });
    assert_eq!(released.as_ref(), Ok(&replacement));
    let back = handed.device();
    assert_eq!((back.0, back.2.as_str()), (None, "\n"));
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
            "command(var, &|binder| measuring(var, binder))",
        ),
        (
            "\nfn measuring(",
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
            (
                "self.release_under(lock,serial,whole)",
                "self.release_under(lock,serial,whole,left)",
            ),
        ],
    );
    let ours = "let lock = OwnerLock::acquire(self.state_dir())";
    assert_eq!(between(kinds, ours, "\n    }\n"), locked);
    let release = replaced(
        between(binding, "pub(crate) fn release_under(", "\n    }\n"),
        &[
            ("pub(crate)fnrelease_under(", "fnreleased_within("),
            (
                "whole:Option<&Recorded>,)->Result<Recorded,String>{",
                "whole:Option<&Recorded>,(kernel,left,ahead):(implKernel,Left<'_>,Ahead<'_>),)->Result<Recorded,String>{",
            ),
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
                "Restoring::of(self,&admitted,kernel,left).ending(ahead)",
            ),
            (
                "self.product_at(dir.clone(),",
                "self.binder.product_at(dir.clone(),",
            ),
        ],
    );
    assert_eq!(between(kinds, "fn released_within(", "\n    }\n"), release);
    let forward = "self.released_within(lock, serial, whole, (SysfsKernel, left, ahead))";
    assert_eq!(kinds.matches(forward).count(), 1, "{forward}");
    let theirs = replaced(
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
                "letlink=self.host.0.driver_link(bdf);",
                "letlink=host.0.driver_link(bdf);",
            ),
            (
                "self.host.0.bind_file(KERNEL_DRIVER)",
                "host.0.bind_file(KERNEL_DRIVER)",
            ),
        ],
    );
    let signature = "fn write(&self, path: &Path, value: &str) -> io::Result<()> {";
    let ours = between(kinds, signature, "\n    }\n");
    let ours = ours.strip_prefix(tokens(signature).as_str()).unwrap();
    let (refusal, forwarded) = ("ifoverrides&&!fits{", "self.kernel.write(path,value)?;");
    for guard in [ours, theirs.as_str()] {
        assert_eq!(guard.matches(refusal).count(), 1, "{guard}");
        assert_eq!(guard.matches(forwarded).count(), 1, "{guard}");
    }
    let admits = |guard: &str| guard[..guard.find(refusal).unwrap()].to_owned();
    let forwards = |guard: &str| guard[guard.find(forwarded).unwrap()..].to_owned();
    assert_eq!(admits(ours), admits(&theirs));
    assert_eq!(forwards(ours), forwards(&theirs));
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

    fn located(
        &self,
        serial: &str,
    ) -> Result<super::super::Resolved, super::super::super::measure::Unlocated> {
        self.kind.located(serial)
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

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: super::super::super::measure::Left<'_>,
    ) -> Result<Recorded, String> {
        let (at, left_ms) = (whole.map_or("by serial", Recorded::bdf), left().as_millis());
        (self.steps.borrow_mut()).push(format!("release {at} with {left_ms} ms left"));
        self.kind.release(serial, whole, left)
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

    fn read_names(&self) -> Vec<String> {
        self.kind.read_names()
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        self.kind.recorded_serial()
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: super::super::super::measure::Left<'_>,
        ahead: super::super::super::measure::Ahead<'_>,
    ) -> Result<Recorded, String> {
        let left_ms = left().as_millis();
        (self.steps.borrow_mut()).push(format!("release_under with {left_ms} ms left"));
        self.kind.release_within(lock, serial, whole, left, ahead)
    }

    fn waits_behind_its_bind(&self) -> bool {
        self.kind.waits_behind_its_bind()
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
            let handed =
                |given: &str| format!("[\"handed {given}\", \"release {at} with 0 ms left\"]");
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
