use std::os::unix::fs::symlink;
use std::path::PathBuf;

use super::binding::{
    BOOT, Binder, Host, INSTANCE, Manifest, OwnerLock, Record, admitted_volume, attached, boot_id,
    held, mappings_path, moved, output_quiet, requests_a_volume_alone, reusable, spawn_quiet,
    without_eni,
};
use super::inputs::Inputs;
use super::measure::{Standing, approved, bind, device as probed, finished, handed_back, release};
use super::measure_steps_tests::{freed, made_host};
use super::measure_tests::{clock, inputs, provenance};
use super::owner::Refused;
use super::owner_tests::Scratch;
use super::record::{Binding, Provenance, ended};
use super::tools::sha256_of;

const SERIAL: &str = "vol0123456789abcdef0";
const OTHER_SERIAL: &str = "vol0123456789abcdef1";
const OTHER_BDF: &str = "0000:00:1e.0";
pub(crate) const EBS: (&str, &str) = ("Amazon Elastic Block Store", "0x8061");
const INSTANCE_STORAGE: (&str, &str) = ("Amazon EC2 NVMe Instance Storage", "0xcd01");

fn written(path: PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub(crate) fn planted(
    host: &Host,
    name: &str,
    bdf: &str,
    serial: &str,
    (model, device): (&str, &str),
) {
    let pci = host.sys().join("bus/pci/devices").join(bdf);
    written(pci.join("vendor"), "0x1d0f\n");
    written(pci.join("device"), &format!("{device}\n"));
    let class = host.sys().join("class/nvme").join(name);
    written(class.join("serial"), &format!("{serial:<20}\n"));
    written(class.join("model"), &format!("{model:<40}\n"));
    symlink(&pci, class.join("device")).unwrap();
    let namespace = class.join(format!("{name}n1"));
    written(namespace.join("nsid"), "1\n");
    written(
        namespace.join("size"),
        &format!("{}\n", (64u64 << 30) / 512),
    );
    written(namespace.join("queue/logical_block_size"), "512\n");
    node(host, &format!("{name}n1"), serial);
}

fn node(host: &Host, namespace: &str, serial: &str) {
    let block = host.sys().join("block").join(namespace);
    written(block.join("device/serial"), &format!("{serial:<20}\n"));
}

fn named(inputs: &Inputs, namespace: &str) -> Inputs {
    Inputs {
        device: PathBuf::from("/dev").join(namespace),
        ..inputs.clone()
    }
}

fn locked(state: &std::path::Path) -> OwnerLock {
    freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned())).unwrap()
}

fn listing(dir: &std::path::Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn a_record_of_another_volume_address_or_kind_is_refused_at_the_attach_check_and_the_release() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    let path = mappings_path(&state);
    mappings.write(&state);
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let lock = locked(&state);
    let (recorded, current) = held(&lock, pair).unwrap().unwrap();
    assert!(current && recorded.serial() == SERIAL);
    let admitted = admitted_volume(&lock, pair, SERIAL, Some(&recorded));
    assert_eq!(admitted.as_ref(), Ok(&recorded));
    let other = admitted_volume(&lock, pair, OTHER_SERIAL, None);
    assert_eq!(other, Err(Refused::new("mappings-volume")));
    let elsewhere = moved(&recorded, OTHER_BDF);
    let rehomed = admitted_volume(&lock, pair, SERIAL, Some(&elsewhere));
    assert_eq!(rehomed, Err(Refused::new("mappings-volume")));
    drop(lock);

    let binder = Binder::new(host, state.clone());
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let refusal = Err("release: the mappings file: mappings-volume".to_owned());
    let other = freed(|| release(OTHER_SERIAL, None, &binder, u64::MAX));
    assert_eq!(other, refusal);
    let rehomed = freed(|| release(SERIAL, Some(&elsewhere), &binder, u64::MAX));
    assert_eq!(rehomed, refusal);
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);

    if let Some(local) = mappings.of_another_kind() {
        local.write(&state);
        let unkind = freed(|| release(SERIAL, None, &binder, u64::MAX));
        assert_eq!(
            unkind,
            Err("release: the mappings file: mappings".to_owned())
        );
    }
}

#[test]
fn a_mappings_file_swapped_behind_the_admission_is_refused_at_the_bind_and_the_attach_check() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let path = mappings_path(&state);
    mappings.write(&state);
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let lock = locked(&state);
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(
        (device.step, device.serial.as_str()),
        (Binding::Reuse, SERIAL)
    );
    let recorded = device.bound.clone().unwrap();
    let admitted = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(admitted.as_ref(), Ok(&recorded));

    mappings.swapped(OTHER_SERIAL, recorded.bdf()).write(&state);
    let refused = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(refused, Err(Refused::new("mappings-volume")));
    assert_ne!(probed(&inputs.base(), &host, &lock).as_ref(), Ok(&device));

    mappings.swapped(SERIAL, OTHER_BDF).write(&state);
    let refused = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(refused, Err(Refused::new("mappings-volume")));
    let binder = Binder::new(host, state.clone());
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let manifest = mappings.manifest();
    let bound = bind(&device, &manifest, &binder, lock, limit, &inputs.base());
    let changed = "the device changed behind its admission".to_owned();
    assert_eq!(bound, Err((changed, Standing::Unrestored)));
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_controller_of_another_kind_is_refused_and_an_ebs_controller_is_admitted_for_a_bind() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), INSTANCE, BOOT);
    planted(&host, "nvme1", "0000:00:1f.0", SERIAL, EBS);
    planted(&host, "nvme2", OTHER_BDF, OTHER_SERIAL, INSTANCE_STORAGE);
    let lock = locked(&state);

    let controller = host.resolved(SERIAL).unwrap();
    assert_eq!(
        (
            controller.namespace(),
            controller.bdf(),
            controller.capacity()
        ),
        ("nvme1n1", "0000:00:1f.0", 64 << 30)
    );
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(
        (device.step, device.serial.as_str()),
        (Binding::Bind, SERIAL)
    );
    assert_eq!((device.size, device.bound.as_ref()), (64 << 30, None));
    assert_eq!(device.resolved, Some(controller));

    assert!(host.resolved(OTHER_SERIAL).is_err());
    let local = probed(&named(&inputs, "nvme2n1").base(), &host, &lock).unwrap_err();
    assert!(local.starts_with("the controller: "), "{local}");
}

#[test]
fn a_device_whose_serial_resolves_to_no_controller_or_to_another_node_is_refused() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), INSTANCE, BOOT);
    planted(&host, "nvme1", "0000:00:1f.0", SERIAL, EBS);
    node(&host, "nvme3n1", OTHER_SERIAL);
    node(&host, "nvme4n1", SERIAL);
    let lock = locked(&state);
    let before = listing(&state);

    assert!(host.resolved(OTHER_SERIAL).is_err());
    let absent = probed(&named(&inputs, "nvme3n1").base(), &host, &lock).unwrap_err();
    assert!(absent.starts_with("the controller: "), "{absent}");
    let elsewhere = probed(&named(&inputs, "nvme4n1").base(), &host, &lock).unwrap_err();
    assert_eq!(elsewhere, "the serial resolves to nvme1n1");
    let unread = probed(&named(&inputs, "nvme5n1").base(), &host, &lock).unwrap_err();
    assert_eq!(unread, "the serial is unreadable");
    assert_eq!(held(&lock, (INSTANCE, BOOT)), Ok(None));
    assert_eq!(listing(&state), before);
}

#[test]
fn the_attach_of_either_form_is_one_forward_to_the_driver_s_attach() {
    let forward = |name: &str| {
        format!(
            "#[inline(always)]\npub(crate) fn attach<'l>(\n    host: &Host,\n    lock: &'l OwnerLock,\n    \
             registration: &mut ArenaRegistration<'_>,\n    config: SpdkConfig,\n    own: Pair,\n    \
             limits: ReservationLimits,\n) -> Result<SpdkDisk<'l>, SpdkAttachError> {{\n    \
             SpdkDisk::{name}(&host.0, &lock.0, registration, config, own, limits)\n}}\n"
        )
    };
    let attach_of = |source: &'static str| {
        let from = source
            .find("#[inline(always)]\npub(crate) fn attach<")
            .unwrap();
        let end = source[from..].find("\n}\n").unwrap() + "\n}\n".len();
        source[from..from + end].to_owned()
    };
    let (head, start) = ("attach_without_authority", "attach_qualification");
    let built = attach_of(include_str!("binding.rs"));
    assert!(built == forward(head) || built == forward(start), "{built}");
    assert_eq!(attach_of(include_str!("binding_start.rs")), forward(start));
    for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
        assert_eq!(source.matches("fn attach<").count(), 1);
    }
}

/// Shared executor files may reference `crate::soak::STORE_DIR` and `crate::soak::SoakFailure` directly.
#[test]
fn the_soak_items_the_start_commit_lacks_stand_behind_the_binding_file() {
    const ROWS: [&str; 12] = [
        "Draw",
        "draw",
        "Tenancy",
        "Records",
        "Reach",
        "read_step",
        "format",
        "begin_replay",
        "window_open",
        "staged_checksum",
        "head_form",
        "forward_single_reach",
    ];
    const MACROS: [&str; 2] = ["head_form", "forward_single_reach"];
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut named = std::collections::BTreeSet::new();
    let mut head_forms = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(&cell).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let form = ["binding.rs", "binding_start.rs", "owner_reach_tests.rs"];
        if !name.ends_with(".rs") || form.contains(&name.as_str()) {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let uses = text.matches(concat!("head_form", "!")).count();
        if uses > 0 {
            head_forms.insert(name.clone(), uses);
        }
        for (at, _) in text.match_indices("crate::soak::") {
            let item: String = text[at + "crate::soak::".len()..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !item.is_empty() {
                named.insert(item);
            }
        }
    }
    let held: std::collections::BTreeSet<String> =
        ["STORE_DIR", "SoakFailure"].map(str::to_owned).into();
    assert!(named.is_subset(&held), "{named:?}");
    let expected: std::collections::BTreeMap<String, usize> =
        [("owner_tests.rs".to_owned(), 1), ("sim.rs".to_owned(), 1)].into();
    assert_eq!(head_forms, expected, "the uses of the head form's macro");
    for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
        assert_eq!(source.matches("macro_rules!").count(), MACROS.len());
        for name in MACROS {
            assert_eq!(
                source.matches(&format!("macro_rules! {name} {{")).count(),
                1,
                "{name}"
            );
        }
    }
    let recipe = include_str!("start-commit-recipe.md");
    for row in ROWS {
        for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
            assert!(source.contains(row), "{row}");
        }
        assert!(recipe.contains(&format!("`{row}")), "{row}");
    }
}

#[test]
fn a_kind_this_form_does_not_attach_is_refused_by_name() {
    assert_eq!(attached("ebs"), Ok(()));
    for kind in ["nvme", "hdd", "ebs-io2", ""] {
        let refused = attached(kind).unwrap_err();
        assert!(refused.starts_with(&format!("kind {kind}: ")), "{refused}");
    }
}

#[test]
fn a_link_or_a_fifo_at_the_mappings_name_is_refused_with_nothing_released() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let binder = Binder::new(host, state.clone());
    let path = mappings_path(&state);
    let aside = scratch.path().join("mappings-aside");
    mappings.write(&state);
    std::fs::rename(&path, &aside).unwrap();
    symlink(&aside, &path).unwrap();
    let kept = std::fs::read(&aside).unwrap();
    let refused_under = |state: &std::path::Path| {
        let lock = freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned()));
        let lock = lock.unwrap();
        let read = held(&lock, pair).unwrap_err();
        assert!(read.starts_with("the mappings file: "), "{read}");
        let admitted = admitted_volume(&lock, pair, SERIAL, None);
        assert_eq!(admitted, Err(Refused::new("mappings")));
    };
    refused_under(&state);
    let refusal = Err("release: the mappings file: mappings".to_owned());
    assert_eq!(freed(|| release(SERIAL, None, &binder, u64::MAX)), refusal);
    assert!(std::fs::symlink_metadata(&path).unwrap().is_symlink());
    assert_eq!(std::fs::read(&aside).unwrap(), kept);

    std::fs::remove_file(&path).unwrap();
    let mut mkfifo = std::process::Command::new("mkfifo");
    assert!(output_quiet(mkfifo.arg(&path)).unwrap().status.success());
    refused_under(&state);
    assert_eq!(freed(|| release(SERIAL, None, &binder, u64::MAX)), refusal);
    let left = std::fs::symlink_metadata(&path).unwrap().file_type();
    assert!(std::os::unix::fs::FileTypeExt::is_fifo(&left));
}

#[test]
fn a_mappings_file_of_the_other_format_is_refused_and_left_in_place() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    let pair = mappings.pair();
    mappings.write_in_the_other_format(&state);
    let path = mappings_path(&state);
    let lock = locked(&state);
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let read = held(&lock, pair).unwrap_err();
    assert_eq!(read, "the mappings file: Version");
    let admitted = admitted_volume(&lock, pair, SERIAL, None);
    assert_eq!(admitted, Err(Refused::new("mappings")));
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), pair.0, pair.1);
    let probe = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert_eq!(probe, "the mappings file: Version");
    drop(lock);
    let binder = Binder::new(host, state.clone());
    let released = freed(|| release(SERIAL, None, &binder, u64::MAX));
    assert_eq!(
        released,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_bind_request_names_the_volume_alone_and_a_request_for_an_eni_is_refused() {
    let manifest = Record::sample().manifest();
    assert!(requests_a_volume_alone(SERIAL, &manifest));
    assert_eq!(without_eni(&|_| None), Ok(()));
    let asked = |name: &str| (name == "KESTRIKE_CELL_ENI").then(|| "eni-0abc".to_owned());
    let refused = without_eni(&asked).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_ENI: "), "{refused}");
    let empty = |name: &str| (name == "KESTRIKE_CELL_ENI").then(String::new);
    assert!(without_eni(&empty).is_err());
}

#[test]
fn a_standing_binding_is_reused_only_under_its_recorded_manifest_on_a_matching_host() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let path = mappings_path(&state);
    mappings.write(&state);
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let lock = locked(&state);
    let other = mappings.of_another_manifest().manifest();
    assert_eq!(
        reusable(&lock, &host, &other),
        Err("the standing binding records another manifest".to_owned())
    );
    let recorded = mappings.manifest();
    assert_eq!(reusable(&lock, &host, &recorded), Err("Kernel".to_owned()));

    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(device.step, Binding::Reuse);
    let binder = Binder::new(host, state.clone());
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &other, &binder, lock, limit, &inputs.base());
    let named = "wc-manifest: the standing binding records another manifest".to_owned();
    assert_eq!(bound, Err((named, Standing::Unrestored)));
    let taken = || OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned());
    let lock = freed(taken).unwrap();
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &recorded, &binder, lock, limit, &inputs.base());
    let named = "wc-manifest: Kernel".to_owned();
    assert_eq!(bound, Err((named, Standing::Unrestored)));
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_standing_binding_under_its_manifest_on_a_matching_host_is_reused() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let sample = Record::sample();
    let pair = sample.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let mappings = sample.approved_on(&host);
    let path = mappings_path(&state);
    mappings.write(&state);
    let manifest = mappings.manifest();
    let lock = locked(&state);
    assert_eq!(reusable(&lock, &host, &manifest), Ok(()));
    let unapproved = sample.manifest();
    assert_eq!(
        reusable(&lock, &host, &unapproved),
        Err("the standing binding records another manifest".to_owned())
    );
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(device.step, Binding::Reuse);
    let binder = Binder::new(host.clone(), state.clone());
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &manifest, &binder, lock, limit, &inputs.base());
    assert_eq!(bound.as_ref(), Ok(device.bound.as_ref().unwrap()));
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);

    let mark = state.join("cell-unstopped");
    std::fs::write(&mark, "").unwrap();
    let lock = locked(&state);
    let unstopped = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(unstopped.contains("reboot the host"), "{unstopped}");
    assert_eq!(std::fs::read(&mark).unwrap(), b"");
    assert_eq!(std::fs::read(&path).unwrap(), before.0);
    drop(lock);
    std::fs::remove_file(&mark).unwrap();

    let release = host.proc().join("sys/kernel/osrelease");
    std::fs::write(&release, "6.1.0-other\n").unwrap();
    let lock = locked(&state);
    assert_eq!(reusable(&lock, &host, &manifest), Err("Kernel".to_owned()));
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &manifest, &binder, lock, limit, &inputs.base());
    let named = "wc-manifest: Kernel".to_owned();
    assert_eq!(bound, Err((named, Standing::Unrestored)));
    let loaded = host.sys().join("module/vfio_pci/srcversion");
    std::fs::write(&release, "6.1.0-wc\n").unwrap();
    std::fs::write(&loaded, "0000\n").unwrap();
    let lock = locked(&state);
    let unloaded = reusable(&lock, &host, &manifest).unwrap_err();
    assert!(unloaded.starts_with("Loaded("), "{unloaded}");
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_manifest_is_read_once_with_the_digest_of_its_bytes_and_a_missing_one_is_refused() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let scratch = Scratch::new();
    let owner = std::fs::metadata(scratch.path()).unwrap().uid();
    let path = scratch.path().join("manifest");
    assert_eq!(Manifest::read(&path, owner), Err("NotFound".to_owned()));
    let text = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    std::fs::write(&path, &text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let read = Manifest::read(&path, owner).unwrap();
    assert_eq!(read.sha256(), sha256_of(text.as_bytes()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert!(Manifest::read(&path, owner.wrapping_add(1)).is_err());
    for writable in [0o620, 0o602, 0o622] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(writable)).unwrap();
        assert!(Manifest::read(&path, owner).is_err(), "{writable:o}");
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(Manifest::read(&path, owner).as_ref(), Ok(&read));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&path, "kernel=6.1.0-wc\n").unwrap();
    let malformed = Manifest::read(&path, owner).unwrap_err();
    assert!(malformed.starts_with("Manifest("), "{malformed}");
    let link = scratch.path().join("link");
    symlink(&path, &link).unwrap();
    assert!(Manifest::read(&link, owner).is_err());
}

#[test]
fn a_missing_manifest_ends_the_run_with_exit_1_its_name_and_no_measure_line() {
    let scratch = Scratch::new();
    let owner = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(scratch.path()).unwrap());
    let inputs = inputs(scratch.path());
    let unread = Manifest::read(&scratch.path().join("absent"), owner);
    let named = "wc-manifest: NotFound".to_owned();
    for (step, standing) in [
        (Binding::Bind, Standing::None),
        (Binding::Reuse, Standing::Unrestored),
        (Binding::RemoveThenBind, Standing::Stale),
    ] {
        let refused = approved(&unread, step).err();
        assert_eq!(refused, Some((named.clone(), standing)));
    }
    let read = Record::sample().manifest();
    assert!(approved(&Ok(read), Binding::Bind).is_ok());

    let provenance = Provenance {
        wc_manifest_sha256: None,
        ..provenance()
    };
    let unjudged = || -> Result<Vec<String>, String> { panic!("the judge started") };
    let released = handed_back(Standing::None, || panic!("a release ran"));
    let end = ended(
        (&inputs, "ebs"),
        Err(named.clone()),
        released,
        unjudged,
        provenance,
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["cut"], named.as_str());
    assert_eq!(end.record["release"], "no bind stood");
    assert!(end.record["wc_manifest_sha256"].is_null());
    let mut out = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut out), 1);
    let printed = String::from_utf8(out).unwrap();
    assert!(printed.contains("\nRECORD ") && !printed.contains("MEASURE "));
    assert_eq!(
        std::fs::read_dir(scratch.path().join("absent"))
            .err()
            .map(|error| error.kind()),
        Some(std::io::ErrorKind::NotFound)
    );
}

#[test]
fn a_covered_or_malformed_boot_or_instance_entry_gives_no_identity() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), INSTANCE, BOOT);
    let pair = (INSTANCE.to_owned(), BOOT.to_owned());
    assert_eq!(host.instance_and_boot(), Some(pair));
    assert!(boot_id(BOOT));
    let hyphens = "-".repeat(36);
    let digits = "0".repeat(36);
    let regrouped = "6f2a9a1c0-000-4000-8000-000000000002";
    let longer = format!("{BOOT}0");
    let fewer = "6f2a9a1c-0000-4000-8000";
    assert_eq!(regrouped.len(), BOOT.len());
    for boot in [
        "the boot",
        "",
        &hyphens,
        &digits,
        &BOOT.to_uppercase(),
        regrouped,
        &longer,
        fewer,
    ] {
        assert!(!boot_id(boot), "{boot}");
        let host = made_host(scratch.path(), INSTANCE, boot);
        assert_eq!(host.instance_and_boot(), None, "{boot}");
    }
    for instance in [
        "",
        "i-",
        "i-0123",
        "i-0123456789ABCDEF0",
        "0123456789abcdef0",
    ] {
        let host = made_host(scratch.path(), instance, BOOT);
        assert_eq!(host.instance_and_boot(), None, "{instance}");
    }

    let host = made_host(scratch.path(), INSTANCE, BOOT);
    let mappings = Record::sample();
    mappings.write(&state);
    let path = mappings_path(&state);
    super::measure::mark(&state, BOOT).unwrap();
    drop(locked(&state));
    let before = (std::fs::read(&path).unwrap(), listing(&state));
    let random = host.proc().join("sys/kernel/random");
    let board = host.sys().join("devices/virtual/dmi/id");
    let genuine = "/dev/root / xfs rw 0 0\n".to_owned();
    let table = host.proc().join("self/mounts");
    for covered in [&random, &board] {
        let inside = covered.strip_prefix(scratch.path()).unwrap();
        let mounts = format!("{genuine}tmpfs /{} tmpfs rw 0 0\n", inside.display());
        std::fs::write(&table, mounts).unwrap();
        assert_eq!(host.instance_and_boot(), None, "{}", covered.display());
        let lock = locked(&state);
        let refused = probed(&inputs.base(), &host, &lock).unwrap_err();
        assert_eq!(refused, "the host's identity");
        drop(lock);
        let binder = Binder::new(host.clone(), state.clone());
        let released = freed(|| release(SERIAL, None, &binder, u64::MAX));
        assert_eq!(released, Err("release: the host's identity".to_owned()));
        assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
    }
    std::fs::write(&table, genuine).unwrap();
    let pair = (INSTANCE.to_owned(), BOOT.to_owned());
    assert_eq!(host.instance_and_boot(), Some(pair));
    let lock = locked(&state);
    let held_off = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(held_off.contains("unproven in this boot"), "{held_off}");
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}
