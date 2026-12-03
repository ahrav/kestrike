use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::super::super::binding_tests::{BDF, EBS, on_driver, planted};
use super::super::super::commands::{Owner, Settle, owner_by, settle_by, stop_by};
use super::super::super::inputs::{Inputs, Reader};
use super::super::super::measure::{
    Reads, Standing, Steps, Stopped, bind, concluded, custody_ended, device as probed, returned,
};
use super::super::super::measure_steps_tests::{freed, made_host};
use super::super::super::measure_tests::{WORKLOAD, clock, inputs, provenance, variables};
use super::super::super::owner::Refused;
use super::super::super::owner_tests::Scratch;
use super::super::super::record::{Binding, Unjudged, ended};
use super::super::{
    Binder, Host, Manifest, OwnerLock, Record, Recorded, held, mappings_path, moved, spawn_quiet,
};
use super::{Local, OWNER_CASE, SERIAL, Stated, VOLUME, owned, stopping};
use crate::bind::{DeviceKind, DeviceRequest, NvmeBinding};

const INSTANCE_STORAGE: (&str, &str) = ("Amazon EC2 NVMe Instance Storage", "0xcd01");
const DIRECT_DISK: (&str, &str) = ("Amazon EC2 NVMe Instance Storage", "0xcd02");
const VOLUME_ID: &str = "vol-0123456789abcdef0";
const VOLUME_SERIAL: &str = "vol0123456789abcdef0";
const SPARE_SERIAL: &str = "AWS1F2E3D4C5B6A7981";
const OTHER_BDF: &str = "0000:00:1e.0";

const CACHE_NAME: &str = "vol-0a1b2c3d4e5f60718";
const LOCAL_SERIAL: &str = "AWS1F2E3D4C5B6A7980";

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

fn var(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let named: HashMap<String, String> = (pairs.iter())
        .map(|(short, value)| (Reader::name(short), (*value).to_owned()))
        .collect();
    move |name| named.get(name).cloned()
}

fn nvme() -> Stated {
    Stated::read(&var(&[(VOLUME, CACHE_NAME), (SERIAL, LOCAL_SERIAL)])).unwrap()
}

fn hdd() -> Stated {
    Stated::read(&var(&[(VOLUME, VOLUME_ID)])).unwrap()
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
        Local::new(Binder::new(self.host.clone(), self.state.clone()), stated)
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
    let refused = |pairs: &[(&str, &str)]| Stated::read(&var(pairs)).unwrap_err();
    let volume = Reader::name(VOLUME);
    assert!(refused(&[(VOLUME, LOCAL_SERIAL), (SERIAL, LOCAL_SERIAL)]).starts_with(&volume));
    assert!(
        refused(&[
            (VOLUME, VOLUME_ID.to_uppercase().as_str()),
            (SERIAL, LOCAL_SERIAL)
        ])
        .starts_with(&volume)
    );
    assert!(refused(&[(SERIAL, LOCAL_SERIAL)]).starts_with(&volume));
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
    assert!(local.resolved(&named).is_err());
    assert!(cell.host.resolved(&named).is_err() && cell.host.resolved(LOCAL_SERIAL).is_err());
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
}

/// The `hdd` and `ebs` entries share PCI pair `1d0f:8061`, so each requires a binding record of the matching kind.
#[test]
fn an_st1_volume_is_requested_by_its_volume_id_and_told_from_an_ebs_volume_by_the_recorded_kind() {
    let stated = hdd();
    assert_eq!(
        (stated.kind, stated.serial.as_str()),
        (DeviceKind::Hdd, VOLUME_SERIAL)
    );
    let request = DeviceRequest::stated(Some(DeviceKind::Hdd), VOLUME_ID, None);
    assert_eq!(stated.request(), request);
    let unnamed = Stated::read(&var(&[(VOLUME, "st1")])).unwrap_err();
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
    assert!(probed(&cell.inputs("nvme1n1").base(), &local, &lock).is_err());
    drop(lock);
    let released = freed(|| local.release(VOLUME_SERIAL, None));
    assert_eq!(
        released,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!(cell.record(), before);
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
    let others = [
        (
            changed(&record, |nvme| nvme.serial = SPARE_SERIAL.to_owned()),
            "serial",
        ),
        (
            changed(&record, |nvme| {
                nvme.volume = "vol-0a1b2c3d4e5f60719".to_owned()
            }),
            "cache name or volume ID",
        ),
        (
            changed(&record, |nvme| nvme.pci = (0x1d0f, 0xcd02)),
            "PCI pair",
        ),
        (
            changed(&record, |nvme| {
                nvme.original_driver = "uio_pci_generic".to_owned()
            }),
            "original driver",
        ),
        (record.of_kind(DeviceKind::Hdd), "kind"),
    ];
    for (other, part) in others {
        other.write(&cell.state);
        let before = cell.record();
        let lock = cell.lock();
        let why = format!("the mappings file records another {part}");
        assert_eq!(local.held(&lock, pair), Err(why.clone()));
        assert_eq!(probed(&base, &local, &lock), Err(why));
        let admitted = local.admitted(&lock, pair, LOCAL_SERIAL, None);
        assert_eq!(admitted, Err(Refused::new("mappings")), "{part}");
        drop(lock);
        let released = freed(|| local.release(LOCAL_SERIAL, None));
        assert_eq!(
            released,
            Err("release: the mappings file: mappings".to_owned())
        );
        assert_eq!(cell.record(), before, "{part}");
    }

    record.write(&cell.state);
    let before = cell.record();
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
    drop(lock);
    for whole in [&elsewhere, &renumbered] {
        let released = freed(|| local.release(LOCAL_SERIAL, Some(whole)));
        let refused = "release: the mappings file: mappings-volume".to_owned();
        assert_eq!(released, Err(refused));
    }
    assert_eq!(cell.record(), before);

    let mut stale = record.clone();
    stale.0.boot = "6f2a9a1c-0000-4000-8000-000000000009".to_owned();
    stale.write(&cell.state);
    let before = cell.record();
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
    assert_eq!(cell.record(), before);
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
    assert!(why.starts_with("bind: "), "{why}");
    assert_eq!((standing, unmoved()), (Standing::None, before.clone()));
    let unbound = local.bind(LOCAL_SERIAL, &approved, false).unwrap_err();
    assert!(!unbound.unrestored && !unbound.manifest, "{unbound:?}");
    let other = local.bind(SPARE_SERIAL, &approved, false).unwrap_err();
    assert_eq!(other.why, "the serial is not the stated one");
    assert_eq!(unmoved(), before);

    let ebs = Planted::new(&record, LOCAL_SERIAL, EBS);
    let local = ebs.local(nvme());
    let lock = ebs.lock();
    let kinded = probed(&ebs.inputs("nvme1n1").base(), &local, &lock).unwrap_err();
    assert!(kinded.starts_with("the controller: KindModel"), "{kinded}");
    assert_eq!(ebs.record(), None);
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

/// After a clean stop, a driver refusal (`Unsupplied`) or session-store refusal (`store`) yields exit 1 and a `cut` ending in the refusal code. A single release removes the binding record, restores the override, and returns the controller to `nvme`. An unproven stop preserves the binding record and device state; its stop mark blocks subsequent probes and releases for that boot.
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
        .bound(state, &handed.recorded, &handed.boot)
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
    assert!(local.resolved(SPARE_SERIAL).is_err());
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
    let workload = WORKLOAD.replacen("\"kind\":\"made\"", &format!("\"kind\":\"{word}\""), 1);
    assert!(
        workload.contains(&format!("\"kind\":\"{word}\",")),
        "{word}"
    );
    std::fs::write(state.join("workload.json"), workload).unwrap();
    let named = variables(state);
    let stated = var(pairs);
    let var = |name: &str| stated(name).or_else(|| named.get(name).cloned());
    Local::worded(&var, Binder::new(Host::system(), state.to_owned()))
}

#[test]
fn each_entry_refuses_ebs_and_every_word_but_its_own_two_ahead_of_any_write_of_state() {
    let scratch = Scratch::new();
    let state = scratch.path();
    let nvme_pairs = [(VOLUME, CACHE_NAME), (SERIAL, LOCAL_SERIAL)];
    let hdd_pairs = [(VOLUME, VOLUME_ID)];
    type Pairs<'p> = &'p [(&'p str, &'p str)];
    let words: [(&str, Pairs<'_>, Option<DeviceKind>); 8] = [
        ("ebs", &nvme_pairs, None),
        ("ebs", &hdd_pairs, None),
        ("made", &nvme_pairs, None),
        ("nvme", &hdd_pairs, None),
        ("hdd", &nvme_pairs, None),
        ("nvme", &[(VOLUME, CACHE_NAME), (SERIAL, "AWS 1")], None),
        ("nvme", &nvme_pairs, Some(DeviceKind::Nvme)),
        ("hdd", &hdd_pairs, Some(DeviceKind::Hdd)),
    ];
    for (word, pairs, kind) in words {
        std::fs::write(state.join("workload.json"), "").unwrap();
        let before = listing(state);
        let made = worded(state, word, pairs);
        assert_eq!(
            made.as_ref().map(|local| local.stated().kind).ok(),
            kind,
            "{word}"
        );
        if let Ok(local) = made {
            assert_eq!(local.attached(word), Ok(()));
            assert!(local.attached("ebs").is_err() && local.attached("made").is_err());
        }
        let var = |name: &str| {
            let named = variables(state);
            var(pairs)(name).or_else(|| named.get(name).cloned())
        };
        let binder = Binder::new(Host::system(), state.to_owned());
        assert_eq!(owned(&var, binder).is_ok(), kind.is_some(), "{word}");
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
            "let binder = kind(binder(&exercise.base))?;",
            "let serial = binder.serial_held(&exercise.base)?;",
            "unentered(&exercise.base.state, ordinal)?;",
            "serve(&exercise, (ordinal, &serial, &shape), &*binder)",
            "Err(reason) => usage(&reason),",
        ],
    );
    ordered(
        "\nfn launched(",
        &[
            "match kind(binder(base)) {",
            "Err(reason) => return usage(&reason),",
            "super::measure::settled(&base.state, 0)",
        ],
    );
    ordered(
        "\npub(crate) fn stop_by(",
        &[
            "match kind(binder(base)) {",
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
    assert_eq!(settle_by(&cell.state, pair, &stop), Settle::Refuse(why));
    assert_eq!(cell.record(), before);
}

#[test]
fn start_names_this_file_s_owner_case_and_passes_the_entry_s_variables() {
    let module = module_path!().strip_prefix("kestrike::").unwrap();
    let owner = format!("{}::owner", module.strip_suffix("::tests").unwrap());
    assert_eq!(OWNER_CASE, owner);
    let binder = || Binder::new(Host::system(), PathBuf::from("/nonexistent"));
    let local = Local::new(binder(), nvme());
    assert_eq!(local.case(), OWNER_CASE);
    let named = |short: &str, value: &str| (Reader::name(short), value.to_owned());
    let passed = [named(VOLUME, CACHE_NAME), named(SERIAL, LOCAL_SERIAL)];
    assert_eq!(local.passed(), passed);
    let st1 = Local::new(binder(), hdd());
    assert_eq!(st1.passed(), [named(VOLUME, VOLUME_ID)]);
    let words =
        super::super::super::units::cased_words("unit", 60, &passed, Path::new("/x"), local.case());
    let exact = words.iter().position(|word| word == "--exact").unwrap();
    assert_eq!(words[exact + 1], OWNER_CASE);
    assert!(words.contains(&format!("--setenv=KESTRIKE_CELL_SERIAL={LOCAL_SERIAL}")));
}

fn rebooted(state: &Path, boot: &str) {
    let path = mappings_path(state);
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<String> = (text.lines())
        .map(|line| match line.starts_with("boot=") {
            true => format!("boot={boot}"),
            false => line.to_owned(),
        })
        .collect();
    assert_ne!(lines.join("\n"), text.trim_end(), "{boot:?}");
    std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
}

/// A stored boot ID that is empty or malformed is no evidence of an earlier boot: with the controller on `nvme`, the probe, the read under the lock, the admission and the release each refuse, and the record's bytes, the driver link and the override stand. A well-formed ID of another boot takes `RemoveThenBind`.
#[test]
fn a_record_of_a_malformed_or_empty_boot_id_is_refused_and_stands_with_its_device_unmoved() {
    let _quiet = spawn_quiet();
    let record = Record::local();
    let cell = Planted::new(&record, LOCAL_SERIAL, INSTANCE_STORAGE);
    let attribute = on_driver(&cell.host, BDF, "nvme");
    let local = cell.local(nvme());
    let (pair, base) = (record.pair(), cell.inputs("nvme1n1").base());
    let unmoved = || {
        let attribute = std::fs::read_to_string(&attribute).unwrap();
        (cell.record(), cell.driver(), attribute)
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

/// The record names `BDF`, whose function sits off the kernel driver, and the stated serial shows on `nvme` at `OTHER_BDF`. The release refuses ahead of the handoff copy: the record's bytes, the state directory's listing, both driver links and both overrides stand. With the stated serial shown by no controller the same release reaches the product.
#[test]
fn a_release_is_refused_where_the_stated_serial_shows_at_another_address_than_the_record_s() {
    let _quiet = spawn_quiet();
    let sample = Record::local();
    let cell = Planted::new(&sample, SPARE_SERIAL, INSTANCE_STORAGE);
    let record = sample.approved_on(&cell.host);
    record.write(&cell.state);
    let class = cell.host.sys().join("class/nvme");
    std::fs::remove_dir_all(class.join("nvme1")).unwrap();
    let recorded_at = on_driver(&cell.host, BDF, "vfio-pci");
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
        let other = cell.host.sys().join("bus/pci/devices").join(OTHER_BDF);
        let links = (cell.driver(), std::fs::read_link(other.join("driver")).ok());
        let overrides = (read(&recorded_at), read(&elsewhere));
        (cell.record(), listing(&cell.state), links, overrides)
    };
    let before = stood();
    for whole in [None, Some(&recorded)] {
        let released = freed(|| local.release(LOCAL_SERIAL, whole));
        let refused = "release: the stated serial resolves at another place than the record's";
        assert_eq!(released, Err(refused.to_owned()));
        assert_eq!(stood(), before);
    }
    std::fs::remove_dir_all(class.join("nvme2")).unwrap();
    assert!(local.resolved(LOCAL_SERIAL).is_err());
    let released = freed(|| local.release(LOCAL_SERIAL, Some(&recorded)));
    let reached = released
        .as_ref()
        .map_err(|why| why.starts_with("release: "));
    assert_ne!(reached, Err(false), "{released:?}");
    assert!(
        !matches!(&released, Err(why) if why.contains("another place")),
        "{released:?}"
    );
}

struct Cycle {
    _scratch: Scratch,
    state: PathBuf,
    vars: HashMap<String, String>,
}

impl Cycle {
    /// A private state directory with the identity record of `serial`, start 1's record and a workload of kind `word`, or `None` where the commands' guard refuses this process's scratch directory.
    fn of(word: &str, pairs: &[(&str, &str)], serial: &str) -> Option<Self> {
        use super::super::super::exercise::{record_name, start_record};
        use super::super::super::{record, state as files};
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        std::fs::create_dir(&state).unwrap();
        let private = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(&state, private).unwrap();
        let in_host = Host::system().in_initial_pid_namespace().ok() == Some(true);
        let premise = super::super::private_state_dir(scratch.path(), euid()).is_ok();
        if !(in_host && premise) {
            eprintln!(
                "skipped: the commands' guard needs the host's PID namespace and a private scratch directory (host's \
                 namespace {in_host}, private {premise})"
            );
            return None;
        }
        let workload = include_str!("../fixtures/workload.json");
        let workload = workload.replacen("\"made-warm\"", &format!("\"{word}\""), 1);
        assert!(
            workload.contains(&format!("\"kind\": \"{word}\"")),
            "{word}"
        );
        let path = scratch.path().join("workload.json");
        std::fs::write(&path, workload).unwrap();
        let mut vars = variables(&state);
        let named = |short: &str| Reader::name(short);
        vars.insert(named("WORKLOAD"), path.to_str().unwrap().to_owned());
        vars.insert(named("ORDINAL"), "1".to_owned());
        vars.extend(
            pairs
                .iter()
                .map(|(short, value)| (named(short), (*value).to_owned())),
        );
        let base = Reader(&|name| vars.get(name).cloned()).base().unwrap();
        let identity = record::identity(&base, serial, "nvme1n1");
        files::publish(&state, record::IDENTITY, identity.as_bytes()).unwrap();
        let boot = super::super::BOOT;
        let start = start_record(&base, 1, boot, (1_000_000, None, None), true);
        files::publish(&state, &record_name("start", 1), start.as_bytes()).unwrap();
        Some(Self {
            _scratch: scratch,
            state,
            vars,
        })
    }

    /// The exit of the owner's entry over this file's factory, with each serial and owner case that reached `serve`.
    fn owner(&self) -> (i32, Vec<(String, &'static str)>) {
        let var = |name: &str| self.vars.get(name).cloned();
        let before = (
            listing(&self.state),
            std::fs::read(mappings_path(&self.state)).ok(),
        );
        let mut seen = Vec::new();
        let caller = (euid(), (0, &Host::system()));
        let exit = owner_by(
            &var,
            caller,
            &|binder| owned(&var, binder),
            |_, turn, owner| {
                seen.push((turn.1.to_owned(), owner.case()));
                0
            },
        );
        let after = (
            listing(&self.state),
            std::fs::read(mappings_path(&self.state)).ok(),
        );
        assert_eq!(after, before, "the owner's reads write nothing");
        (exit, seen)
    }
}

fn euid() -> u32 {
    // SAFETY: `geteuid` always returns the calling process's effective user ID.
    unsafe { libc::geteuid() }
}

/// The owner's entry reads the record its start wrote under its own kind: a record of the stated parts whose serial is the identity record's reaches `serve`, and a record of another kind, of another stated part or of another serial than the identity record's ends with exit 2 ahead of `serve`.
#[test]
fn the_owner_of_each_kind_reaches_its_serve_over_the_record_its_start_wrote() {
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
        let Some(cycle) = Cycle::of(word, pairs, serial) else {
            return;
        };
        let reached = (0, vec![(serial.to_owned(), OWNER_CASE)]);
        assert_eq!(cycle.owner(), reached, "{word}: no record");
        own.write(&cycle.state);
        assert_eq!(cycle.owner(), reached, "{word}: its own record");
        let renamed = changed(&own, |nvme| nvme.pci = (0x1d0f, 0xcd02));
        for (refused, part) in [
            (other, "kind"),
            (renamed, "PCI pair"),
            (own.with_eni(), "ENI"),
        ] {
            refused.write(&cycle.state);
            assert_eq!(cycle.owner(), (2, Vec::new()), "{word}: another {part}");
        }
        let foreign = Cycle::of(word, pairs, SPARE_SERIAL).unwrap();
        assert_eq!(foreign.owner().0, 0, "{word}: no record");
        own.write(&foreign.state);
        let unheld = (2, Vec::new());
        assert_eq!(foreign.owner(), unheld, "{word}: another identity serial");
    }
}

struct Running {
    live: Vec<String>,
    stopped: Vec<String>,
}

impl super::super::super::units::Units for Running {
    fn active(&mut self, _: &str) -> Result<Vec<super::super::super::units::Live>, String> {
        self.live.retain(|unit| !self.stopped.contains(unit));
        let shown = |unit: &String| super::super::super::units::Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
        };
        Ok(self.live.iter().map(shown).collect())
    }

    fn stop(&mut self, unit: &str) -> Result<super::super::super::units::Stopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(super::super::super::units::Stopped::Ended)
    }
}

/// `stop` of one kind over a standing record of another kind or of another stated part ends with exit 2 while the cycle's unit runs: no unit is asked to stop, and the record's bytes and the state directory's listing stand. Over a record of its own parts, and over no record, the same `stop` asks the unit to stop.
#[test]
fn a_stop_refuses_a_record_of_another_kind_or_stated_part_ahead_of_any_unit_s_stop() {
    let _quiet = spawn_quiet();
    let hdd_pairs = [(VOLUME, VOLUME_ID)];
    let other_volume = changed(&Record::st1(), |nvme| {
        nvme.volume = "vol-0123456789abcdef1".to_owned()
    });
    let rows = [
        (Some(Record::sample()), Some("kind")),
        (Some(Record::local()), Some("kind")),
        (Some(other_volume), Some("cache name or volume ID")),
        (Some(Record::st1()), None),
        (None, None),
    ];
    for (record, part) in rows {
        let Some(cycle) = Cycle::of("hdd", &hdd_pairs, VOLUME_SERIAL) else {
            return;
        };
        if let Some(record) = &record {
            record.write(&cycle.state);
        }
        let var = |name: &str| cycle.vars.get(name).cloned();
        let made = stopping(&var, Binder::new(Host::system(), cycle.state.clone()));
        let refusal = part.map(|part| format!("the mappings file records another {part}"));
        assert_eq!(made.err(), refusal, "{part:?}");
        let base = Reader(&var).base().unwrap();
        let unit = super::super::super::units::unit_name(&base, 1);
        let mut units = Running {
            live: vec![unit.clone()],
            stopped: Vec::new(),
        };
        let before = (
            listing(&cycle.state),
            std::fs::read(mappings_path(&cycle.state)).ok(),
        );
        let caller = (euid(), (0, &Host::system()));
        let kind = |binder: Binder| stopping(&var, binder);
        let exit = stop_by(&base, caller, &kind, &mut units, &mut clock());
        match part {
            Some(_) => {
                assert_eq!((exit, units.stopped.len()), (2, 0), "{part:?}");
                let after = (
                    listing(&cycle.state),
                    std::fs::read(mappings_path(&cycle.state)).ok(),
                );
                assert_eq!(after, before, "{part:?}");
            }
            None => assert_eq!((exit, &units.stopped), (1, &vec![unit]), "{record:?}"),
        }
    }
}
