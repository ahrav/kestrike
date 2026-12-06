use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use super::binding::{
    BOOT, Binder, Check, Host, INSTANCE, Manifest, OwnerLock, Record, RecordStep, Recorded,
    Restoring, SCRIPT, Scripted, admitted_volume, attached, boot_id, controller_of,
    handoff_cleared_with, held, mappings_path, moved, requests_a_volume_alone, reusable,
    spawn_quiet, without_eni,
};
use super::inputs::Inputs;
use super::measure::{
    Device, Standing, approved, as_admitted, bind, device as probed, finished, handed_back,
    held_to, release, returned,
};
use super::measure_steps_tests::{freed, made_host};
use super::measure_tests::{clock, inputs, provenance};
use super::owner::Refused;
use super::owner_tests::{Scratch, scripted};
use super::record::{Binding, Provenance, Unjudged, ended};
use super::tools::sha256_of;

pub(crate) const SERIAL: &str = "vol0123456789abcdef0";
const OTHER_SERIAL: &str = "vol0123456789abcdef1";
pub(crate) const THIRD_SERIAL: &str = "vol0123456789abcdef2";
pub(crate) const BDF: &str = "0000:00:1f.0";
const OTHER_BDF: &str = "0000:00:1e.0";
const HANDOFF: &str = "cell-release";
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

pub(crate) fn stated(host: &Host, name: &str, serial: &str) {
    let class = host.sys().join("class/nvme").join(name);
    written(class.join("serial"), &format!("{serial:<20}\n"));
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

pub(crate) fn locked(state: &std::path::Path) -> OwnerLock {
    freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned())).unwrap()
}

fn listing(dir: &std::path::Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

pub(crate) fn rebooted(state: &std::path::Path, boot: &str) {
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
    let other = freed(|| release(OTHER_SERIAL, None, &binder, || u64::MAX));
    assert_eq!(other, refusal);
    let rehomed = freed(|| release(SERIAL, Some(&elsewhere), &binder, || u64::MAX));
    assert_eq!(rehomed, refusal);
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);

    if let Some(local) = mappings.of_another_kind() {
        local.write(&state);
        let unkind = freed(|| release(SERIAL, None, &binder, || u64::MAX));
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
    on_driver(&host, BDF, "vfio-pci");
    on_driver(&host, OTHER_BDF, "vfio-pci");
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
    let expected = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => forward(start),
        false => forward(head),
    };
    assert_eq!(attach_of(include_str!("binding.rs")), expected);
    assert_eq!(attach_of(include_str!("binding_start.rs")), forward(start));
    for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
        assert_eq!(source.matches("fn attach<").count(), 1);
    }
}

/// Besides `attach`, the binding forms differ in `forward_single_reach!` so both can share the capped driver's `Disk` impl. The head form expands to a single `single_reach` method that delegates to `self.disk.single_reach()`; the start form expands to an empty token stream.
#[test]
fn the_capped_driver_takes_one_item_from_the_binding_file_and_none_in_the_start_form() {
    let stated = "macro_rules! forward_single_reach {\n    () => {\n        \
                  fn single_reach(&self) -> Option<crate::storage::SingleReach<'_>> {\n            \
                  self.disk.single_reach()\n        }\n    };\n}\npub(crate) use forward_single_reach;\n";
    let absent = "macro_rules! forward_single_reach {\n    () => {};\n}\npub(crate) use forward_single_reach;\n";
    let forward_of = |source: &'static str| {
        let from = source.find("macro_rules! forward_single_reach {").unwrap();
        let end = "pub(crate) use forward_single_reach;\n";
        let to = source[from..].find(end).unwrap() + end.len();
        &source[from..from + to]
    };
    let expected = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => absent,
        false => stated,
    };
    assert_eq!(forward_of(include_str!("binding.rs")), expected);
    assert_eq!(forward_of(include_str!("binding_start.rs")), absent);
    for source in [include_str!("binding.rs"), include_str!("binding_start.rs")] {
        assert_eq!(source.matches("macro_rules!").count(), 1);
    }
    let cap = include_str!("cap.rs");
    assert_eq!(cap.matches("binding::").count(), 1);
    assert!(cap.contains("\n    super::binding::forward_single_reach!();\n"));
}

const ADAPTER: &str = "adapter";
const ATTACH: &str = "attach";
const FORWARD: &str = "forward";
const VERDICT: &str = "verdict";

/// Each `(category, head_text, start_text)` entry replaces one or more complete lines of `binding.rs` with `start_text` to produce `binding_start.rs`. Entries follow file order. `adapter` covers `bind` API differences; `attach` covers driver attachment; `verdict` covers block-write verdicts in checkpoint seals, metadata areas, and their tests; `forward` covers the capped driver's single-reach forward and its test.
const REPLACEMENTS: [(&str, &str, &str); 35] = [
    (
        ADAPTER,
        "//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name an EBS volume in each resolution and bind request.\n",
        "//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name the volume by its serial in each resolution and bind request.\n",
    ),
    (
        ADAPTER,
        concat!(
            "    self, BindError, BindRequest, Controller, DeviceKind, DeviceRequest, IdentityError, Kernel,\n",
            "    Mappings, MappingsError, NvmeBinding, Started, SysfsKernel, VfioPosture, WcManifest, serial_of,\n",
        ),
        concat!(
            "    self, BindError, BindRequest, Controller, IdentityError, Kernel, Mappings, MappingsError,\n",
            "    NvmeBinding, Started, SysfsKernel, VfioPosture, WcManifest, serial_of,\n",
        ),
    ),
    (ADAPTER, "mod kinds;\n\n", ""),
    (
        ADAPTER,
        "pub(crate) struct Recorded(NvmeBinding);\n",
        concat!(
            "pub(crate) struct Recorded {\n",
            "    nvme: NvmeBinding,\n",
            "    serial: String,\n",
            "}\n",
        ),
    ),
    (
        ADAPTER,
        "        (self.0.resolve(&DeviceRequest::ebs(serial)))\n",
        "        (self.0.resolve(serial))\n",
    ),
    (
        ADAPTER,
        "        match self.0.resolve(&DeviceRequest::ebs(serial)) {\n",
        "        match self.0.resolve(serial) {\n",
    ),
    (
        ATTACH,
        "    SpdkDisk::attach_without_authority(&host.0, &lock.0, registration, config, own, limits)\n",
        "    SpdkDisk::attach_qualification(&host.0, &lock.0, registration, config, own, limits)\n",
    ),
    (
        VERDICT,
        "type Seal = (Crc32c, crate::storage::device::BlockWrite);\n",
        "type Seal = Crc32c;\n",
    ),
    (
        VERDICT,
        "    Some((Crc32c::detect(), storage.block_write()?))\n",
        concat!("    let _ = storage;\n", "    Some(Crc32c::detect())\n"),
    ),
    (
        VERDICT,
        "    Area::new(profile, units, facts.block_write)\n",
        concat!("    let _ = facts;\n", "    Area::new(profile, units)\n"),
    ),
    (
        VERDICT,
        concat!(
            "\n",
            "mod verdict_tests {\n",
            "    use super::super::ops::{Op, Outcome};\n",
            "    use super::super::owner::{CellRig, Opened, Storages, stop};\n",
            "    use super::super::owner_tests::{\n",
            "        KEYS, Scratch, all, clean_stop, drive, opened, private, put, shape, zero,\n",
            "    };\n",
            "    use super::super::sim::Sim;\n",
            "    use super::super::state;\n",
            "    use super::{area, seal};\n",
            "    use crate::failover::records::ACTIVATION_UNIT;\n",
            "    use crate::storage::Disk;\n",
            "    use crate::storage::PersistenceProfile;\n",
            "    use crate::storage::device::BlockWrite;\n",
            "    use crate::storage::owner_fixture::TestPlatform;\n",
            "    use crate::storage::recovery::AreaRefusal;\n",
            "    use crate::storage::volume_fixture::OneBlock;\n",
            "\n",
            "    #[test]\n",
            "    fn the_seal_holds_no_verdict_until_the_storage_does_and_then_the_storage_s() {\n",
            "        let storage = crate::storage::owner_fixture::storage(2);\n",
            "        assert!(seal(&storage).is_none());\n",
            "        for write in [BlockWrite::Sealed, BlockWrite::Atomic] {\n",
            "            storage.set_block_write(write).unwrap();\n",
            "            assert_eq!(seal(&storage).map(|(_, held)| held), Some(write));\n",
            "        }\n",
            "    }\n",
            "\n",
            "    /// The fixture's 4096-byte unit distinguishes the two verdicts: `Area::new` accepts it under `Atomic` and returns `AreaRefusal::SealedUnit` under `Sealed`.\n",
            "    #[test]\n",
            "    fn the_area_is_built_under_the_block_write_verdict_of_the_attach_facts() {\n",
            "        let mut facts = crate::storage::volume_fixture::facts_for(1 << 22, 16_384);\n",
            "        let profile = PersistenceProfile::derive(&facts).expect(\"the fixture's profile derives\");\n",
            "        let units = ACTIVATION_UNIT + 1;\n",
            "        facts.block_write = BlockWrite::Atomic;\n",
            "        let atomic = area(profile.clone(), units, &facts).map(|area| area.block_write());\n",
            "        assert_eq!(atomic, Ok(BlockWrite::Atomic));\n",
            "        facts.block_write = BlockWrite::Sealed;\n",
            "        let sealed = area(profile, units, &facts).map(|area| area.block_write());\n",
            "        assert_eq!(sealed, Err(AreaRefusal::SealedUnit { unit: 4096 }));\n",
            "    }\n",
            "\n",
            "    #[test]\n",
            "    fn zeroing_under_the_sealed_verdict_leaves_no_saved_state() {\n",
            "        let _facts = OneBlock::hold(BlockWrite::Sealed);\n",
            "        let scratch = Scratch::new();\n",
            "        let arena = shape().arena(TestPlatform::heap(4096));\n",
            "        let mut rig = Sim::new(&arena, shape().bytes);\n",
            "        let storages = Storages::default();\n",
            "        let (record, mut tenure) = opened(&mut rig, scratch.path(), &storages);\n",
            "        assert_eq!((record.open, record.owner_file), (Opened::Cold, false));\n",
            "        let filled = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));\n",
            "        assert_eq!(filled, vec![Outcome::Acked; KEYS as usize]);\n",
            "        clean_stop(&mut rig, tenure).unwrap();\n",
            "        let disk = rig.driver().unwrap();\n",
            "        let held = disk.attach_facts().map(|facts| facts.block_write);\n",
            "        rig.stop_driver(disk).unwrap();\n",
            "        assert_eq!(held, Some(BlockWrite::Sealed));\n",
            "        assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());\n",
            "        let store = scratch.path().join(crate::soak::STORE_DIR);\n",
            "        private(&store);\n",
            "        put(&store.join(\"watermark\"), b\"x\").unwrap();\n",
            "        let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;\n",
            "        let marked = prefix + 4 * crate::storage::IO_UNIT;\n",
            "        rig.media.borrow_mut()[..marked].fill(0xA5);\n",
            "        let payload = rig.media.borrow()[prefix..].to_vec();\n",
            "\n",
            "        zero(&mut rig, scratch.path(), &shape()).unwrap();\n",
            "        assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));\n",
            "        assert!(rig.media.borrow()[prefix..] == payload[..]);\n",
            "        assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);\n",
            "        assert!(!store.exists());\n",
            "        assert!(!scratch.path().join(\"soak-store.removed\").exists());\n",
            "        let storages = Storages::default();\n",
            "        let (record, tenure) = opened(&mut rig, scratch.path(), &storages);\n",
            "        assert_eq!(\n",
            "            (record.open, record.owner_file, record.fallback),\n",
            "            (Opened::Cold, false, false)\n",
            "        );\n",
            "        assert!(rig.media.borrow()[..prefix].iter().any(|&byte| byte != 0));\n",
            "        stop(&mut rig, tenure).unwrap();\n",
            "    }\n",
            "}\n",
        ),
        "",
    ),
    (
        FORWARD,
        "/// `Capped` preserves the inner driver's single-reach statement.\n",
        "",
    ),
    (
        FORWARD,
        concat!(
            "    () => {\n",
            "        fn single_reach(&self) -> Option<crate::storage::SingleReach<'_>> {\n",
            "            self.disk.single_reach()\n",
            "        }\n",
            "    };\n",
        ),
        "    () => {};\n",
    ),
    (
        FORWARD,
        concat!(
            "\n",
            "mod reach_tests {\n",
            "    use super::super::cap::Capped;\n",
            "    use crate::storage::volume_fixture::{attached, config_for};\n",
            "    use crate::storage::{Disk, IO_UNIT, gate_fixture};\n",
            "\n",
            "    #[test]\n",
            "    fn the_capped_driver_returns_the_single_reach_statement_of_the_inner_driver() {\n",
            "        let (disk, control) = attached(config_for(7));\n",
            "        let cap = disk.geometry().capacity - IO_UNIT as u64;\n",
            "        let capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();\n",
            "        assert!(capped.single_reach().is_none());\n",
            "        control.state_single_reach(\n",
            "            gate_fixture::own(),\n",
            "            crate::failover::records::Reach::Instance,\n",
            "        );\n",
            "        let reach = capped.single_reach().map(|reach| reach.own());\n",
            "        assert_eq!(reach, Some(gate_fixture::own()));\n",
            "    }\n",
            "}\n",
        ),
        "",
    ),
    (
        ADAPTER,
        concat!(
            "    if nvme.kind != DeviceKind::Ebs {\n",
            "        return Err(\"the mappings file records a device of another kind\".to_owned());\n",
            "    }\n",
            "    if serial_of(&nvme.volume).as_deref() != Some(nvme.serial.as_str()) {\n",
            "        return Err(\"the mappings file records a serial of another volume ID\".to_owned());\n",
            "    }\n",
        ),
        concat!(
            "    let serial = serial_of(&nvme.volume).ok_or(\"the mappings file records no volume ID\")?;\n",
            "    let recorded = Recorded {\n",
            "        nvme: nvme.clone(),\n",
            "        serial,\n",
            "    };\n",
        ),
    ),
    (
        ADAPTER,
        concat!(
            "        Ok(()) => Ok((Recorded(nvme.clone()), true)),\n",
            "        Err(MappingsError::Boot) if boot_id(&mappings.boot) => Ok((Recorded(nvme.clone()), false)),\n",
        ),
        concat!(
            "        Ok(()) => Ok((recorded, true)),\n",
            "        Err(MappingsError::Boot) if boot_id(&mappings.boot) => Ok((recorded, false)),\n",
        ),
    ),
    (
        ADAPTER,
        "/// format 4 record that `standing` admits or a valid format 3 record. It returns `Err` for every other record.\n",
        "/// format 3 record that `standing` admits. It returns `Err` for every other record.\n",
    ),
    (
        ADAPTER,
        "        let saved = self.record.0.original_override.as_deref().unwrap_or(\"\\n\");\n",
        concat!(
            "        let saved = self\n",
            "            .record\n",
            "            .nvme\n",
            "            .original_override\n",
            "            .as_deref()\n",
            "            .unwrap_or(\"\\n\");\n",
        ),
    ),
    (
        ADAPTER,
        "        device: Some(DeviceRequest::ebs(serial)),\n",
        "        volume: Some(serial),\n",
    ),
    (
        ADAPTER,
        concat!(
            "    let named = DeviceRequest {\n",
            "        kind: DeviceKind::Ebs,\n",
            "        volume: serial,\n",
            "        serial: None,\n",
            "    };\n",
            "    request.device == Some(named) && request.eni.is_none() && request.others.is_empty()\n",
        ),
        "    request.volume == Some(serial) && request.eni.is_none() && request.others.is_empty()\n",
    ),
    (
        ADAPTER,
        "            Ok(mappings) => Ok(mappings.nvme.map(Recorded)),\n",
        concat!(
            "            Ok(mappings) => Ok(mappings\n",
            "                .nvme\n",
            "                .and_then(|nvme| serial_of(&nvme.volume).map(|serial| Recorded { nvme, serial }))),\n",
        ),
    ),
    (
        ADAPTER,
        "        &self.0.serial\n",
        "        &self.serial\n",
    ),
    (ADAPTER, "        &self.0.bdf\n", "        &self.nvme.bdf\n"),
    (ADAPTER, "        self.0.nsid\n", "        self.nvme.nsid\n"),
    (
        ADAPTER,
        "        self.0.capacity\n",
        "        self.nvme.capacity\n",
    ),
    (
        ADAPTER,
        concat!(
            "        self.0.nsid == expected.0.nsid\n",
            "            && self.0.sector_size == expected.0.sector_size\n",
            "            && self.0.capacity == expected.0.capacity\n",
        ),
        concat!(
            "        self.0.nsid == expected.nvme.nsid\n",
            "            && self.0.sector_size == expected.nvme.sector_size\n",
            "            && self.0.capacity == expected.nvme.capacity\n",
        ),
    ),
    (
        ADAPTER,
        "            nvme.serial = serial.to_owned();\n",
        "",
    ),
    (
        ADAPTER,
        concat!(
            "        let mut other = self.0.clone();\n",
            "        other.nvme.as_mut()?.kind = DeviceKind::Nvme;\n",
            "        Some(Self(other))\n",
        ),
        "        None\n",
    ),
    (
        ADAPTER,
        concat!(
            "        let mut other = self.0.clone();\n",
            "        other.nvme.as_mut()?.serial = serial.to_owned();\n",
            "        Some(Self(other))\n",
        ),
        concat!("        let _ = serial;\n", "        None\n"),
    ),
    (
        ADAPTER,
        "        format!(\"the mappings record of format 3: {key}={value}\")\n",
        concat!(
            "        let _ = value;\n",
            "        match key {\n",
            "            \"nvme.original_driver\" => {\n",
            "                \"the mappings file records another original driver than nvme\".to_owned()\n",
            "            }\n",
            "            _ => format!(\"the mappings record: Format({key:?})\"),\n",
            "        }\n",
        ),
    ),
    (
        ADAPTER,
        "        let added = [\"nvme.kind=\", \"nvme.serial=\", \"nvme.pci=\"];\n",
        "",
    ),
    (
        ADAPTER,
        concat!(
            "        assert!(version.ends_with(\"=4\"), \"{version}\");\n",
            "        let lines: Vec<&str> = (fields.lines())\n",
            "            .filter(|line| !added.iter().any(|key| line.starts_with(key)))\n",
            "            .collect();\n",
            "        let version = version.replace(\"=4\", \"=3\");\n",
            "        fs::write(&path, format!(\"{version}\\n{}\\n\", lines.join(\"\\n\"))).unwrap();\n",
        ),
        concat!(
            "        assert!(version.ends_with(\"=3\"), \"{version}\");\n",
            "        let version = version.replace(\"=3\", \"=4\");\n",
            "        let serial = (self.0.nvme.as_ref()).and_then(|nvme| serial_of(&nvme.volume));\n",
            "        let added = format!(\n",
            "            \"nvme.kind=ebs\\nnvme.serial={}\\nnvme.pci=1d0f:8061\\n\",\n",
            "            serial.unwrap()\n",
            "        );\n",
            "        let at = fields.find(\"eni.\").unwrap_or(fields.len());\n",
            "        let (nvme, eni) = fields.split_at(at);\n",
            "        fs::write(&path, format!(\"{version}\\n{nvme}{added}{eni}\")).unwrap();\n",
        ),
    ),
    (
        ADAPTER,
        "    moved.0.bdf = bdf.to_owned();\n",
        "    moved.nvme.bdf = bdf.to_owned();\n",
    ),
    (
        ADAPTER,
        "    let held = &recorded.0;\n",
        "    let held = &recorded.nvme;\n",
    ),
    (
        ADAPTER,
        concat!(
            "        kind: held.kind,\n",
            "        serial: held.serial.clone(),\n",
            "        pci: held.pci,\n",
        ),
        "",
    ),
];

/// `place` names the line of `text` that holds the byte at `byte`, with the line's text.
fn place(name: &str, text: &str, byte: usize) -> String {
    let before = &text.as_bytes()[..byte.min(text.len())];
    let number = before.iter().filter(|&&byte| byte == b'\n').count() + 1;
    let from = before.iter().rposition(|&byte| byte == b'\n');
    let from = from.map_or(0, |feed| feed + 1);
    let line = text[from..].lines().next().unwrap_or("");
    format!("{name} line {number}: {line}")
}

/// The two forms are one text apart from the listed replacements. Every byte between two replacements is compared directly, so an edit of both forms passes with the list as it is, and an edit of one form fails with the word of the replacement nearest the first byte that differs. Byte-equal files, the start checkout behind the recipe's copy, pass.
#[test]
fn the_two_forms_of_the_binding_file_differ_in_the_listed_replacements_alone() {
    let (head, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    if head == start {
        return;
    }
    let same = |head: &str, start: &str| {
        let pairs = head.bytes().zip(start.bytes());
        pairs.take_while(|(head, start)| head == start).count()
    };
    let differing = |word: &str, in_head: usize, in_start: usize| {
        format!(
            "{word}: the forms differ outside the listed replacements\n{}\n{}",
            place("binding.rs", head, in_head),
            place("binding_start.rs", start, in_start)
        )
    };
    let (mut from_head, mut from_start) = (0, 0);
    let mut last = REPLACEMENTS[0].0;
    for (word, in_head, in_start) in REPLACEMENTS {
        assert!(!in_head.is_empty(), "{word}: {in_start:?}");
        let Some(gap) = head[from_head..].find(in_head) else {
            let behind = place("binding.rs", head, from_head);
            panic!("{word}: no {in_head:?} behind {behind}");
        };
        let rest = &start[from_start..];
        let shared = same(&head[from_head..from_head + gap], rest);
        if shared < gap {
            let nearest = if shared < gap - shared { last } else { word };
            let (in_head, in_start) = (from_head + shared, from_start + shared);
            panic!("{}", differing(nearest, in_head, in_start));
        }
        if !rest[gap..].starts_with(in_start) {
            let at = place("binding_start.rs", start, from_start + gap);
            panic!("{word}: no {in_start:?} at {at}");
        }
        from_head += gap + in_head.len();
        from_start += gap + in_start.len();
        last = word;
    }
    let (tail, rest) = (&head[from_head..], &start[from_start..]);
    let shared = same(tail, rest);
    if tail != rest {
        let (in_head, in_start) = (from_head + shared, from_start + shared);
        panic!("{}", differing(last, in_head, in_start));
    }
}

/// `warmed.patch` carries the function `warmed` into a checkout of the start commit. Its added lines, in order, stand as one contiguous run of lines in this tree's `storage/volume/warm_cycle_tests.rs`, so the case fails where that function and the patch differ in a line.
#[test]
fn the_patch_of_warmed_adds_the_lines_of_this_tree_s_function() {
    let patch = include_str!("warmed.patch");
    let file = include_str!("../../../../volume/warm_cycle_tests.rs");
    let added: Vec<&str> = (patch.lines())
        .filter(|line| !line.starts_with("+++"))
        .filter_map(|line| line.strip_prefix('+'))
        .collect();
    assert_eq!(added.len(), 7, "{added:#?}");
    let named = |line: &&&str| line.starts_with("pub(crate) fn warmed(");
    assert_eq!(added.iter().filter(named).count(), 1);
    let lines: Vec<&str> = file.lines().collect();
    let runs = (lines.windows(added.len())).filter(|run| *run == added.as_slice());
    assert_eq!(runs.count(), 1, "{added:#?}");
}

#[test]
fn private_state_dir_admits_a_private_directory_and_names_a_group_or_other_writable_entry() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let owner = std::fs::metadata(scratch.path()).unwrap().uid();
    let (parent, state) = (
        scratch.path().join("parent"),
        scratch.path().join("parent/state"),
    );
    let mode = |path: &PathBuf, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    std::fs::create_dir(&parent).unwrap();
    std::fs::create_dir(&state).unwrap();
    mode(&parent, 0o700);
    mode(&state, 0o700);
    let checked = |path: &PathBuf| super::binding::private_state_dir(path, owner);
    if checked(&scratch.path().to_path_buf()).is_err() {
        assert!(
            checked(&state).is_err(),
            "an ancestor of the scratch directory is shared"
        );
        return;
    }
    assert_eq!(checked(&state), Ok(()));
    mode(&parent, 0o770);
    assert_eq!(checked(&state), Err(parent.clone()));
    mode(&parent, 0o700);
    mode(&state, 0o702);
    assert_eq!(checked(&state), Err(state.clone()));
    mode(&state, 0o700);
    assert_eq!(checked(&state), Ok(()));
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
    let _quiet = spawn_quiet();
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
    assert_eq!(
        freed(|| release(SERIAL, None, &binder, || u64::MAX)),
        refusal
    );
    assert!(std::fs::symlink_metadata(&path).unwrap().is_symlink());
    assert_eq!(std::fs::read(&aside).unwrap(), kept);

    std::fs::remove_file(&path).unwrap();
    let mut mkfifo = std::process::Command::new("mkfifo");
    assert!(mkfifo.arg(&path).output().unwrap().status.success());
    refused_under(&state);
    assert_eq!(
        freed(|| release(SERIAL, None, &binder, || u64::MAX)),
        refusal
    );
    let left = std::fs::symlink_metadata(&path).unwrap().file_type();
    assert!(std::os::unix::fs::FileTypeExt::is_fifo(&left));
}

#[test]
fn a_mappings_file_of_the_other_format_is_refused_and_left_in_place() {
    let _quiet = spawn_quiet();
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
    let released = freed(|| release(SERIAL, None, &binder, || u64::MAX));
    assert_eq!(
        released,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!((std::fs::read(&path).unwrap(), listing(&state)), before);
}

#[test]
fn a_bind_request_names_the_volume_alone_and_a_request_for_an_eni_is_refused() {
    let manifest = Record::sample().manifest();
    for serial in [SERIAL, OTHER_SERIAL] {
        assert!(requests_a_volume_alone(serial, &manifest), "{serial}");
    }
    assert_eq!(without_eni(&|_| None), Ok(()));
    let asked = |name: &str| (name == "KESTRIKE_CELL_ENI").then(|| "eni-0abc".into());
    let refused = without_eni(&asked).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_ENI: "), "{refused}");
    let empty = |name: &str| (name == "KESTRIKE_CELL_ENI").then(std::ffi::OsString::new);
    assert!(without_eni(&empty).is_err());
}

#[test]
fn a_standing_binding_is_reused_only_under_its_recorded_manifest_on_a_matching_host() {
    let _quiet = spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let path = mappings_path(&state);
    mappings.write(&state);
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    on_driver(&host, BDF, "vfio-pci");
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
    let _quiet = spawn_quiet();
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
    on_driver(&host, BDF, "vfio-pci");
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
    let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let released = handed_back(Standing::None, |_| panic!("a release ran"));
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
    let absent = end.record.get("wc_manifest_sha256");
    assert_eq!(absent, Some(&serde_json::Value::Null));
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
    let _quiet = spawn_quiet();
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
        let released = freed(|| release(SERIAL, None, &binder, || u64::MAX));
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

/// A state directory whose record is approved on its host, with the recorded controller and a second EBS controller on the kernel driver, the state in which the product's release restores a device with one override write.
pub(crate) struct Bound {
    scratch: Scratch,
    pub(crate) state: PathBuf,
    host: Host,
    pub(crate) mappings: Record,
    recorded: Recorded,
    restored: PathBuf,
    untouched: PathBuf,
}

pub(crate) fn on_driver(host: &Host, bdf: &str, driver: &str) -> PathBuf {
    let pci = host.sys().join("bus/pci/devices").join(bdf);
    let bound = host.sys().join("bus/pci/drivers").join(driver);
    std::fs::create_dir_all(&bound).unwrap();
    std::fs::create_dir_all(&pci).unwrap();
    symlink(&bound, pci.join("driver")).unwrap();
    let attribute = pci.join("driver_override");
    written(attribute.clone(), "(null)\n");
    attribute
}

impl Bound {
    pub(crate) fn on(driver: &str) -> Self {
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        std::fs::create_dir(&state).unwrap();
        let sample = Record::sample();
        let pair = sample.pair();
        let host = made_host(scratch.path(), pair.0, pair.1);
        let mappings = sample.approved_on(&host);
        mappings.write(&state);
        let lock = locked(&state);
        let (recorded, current) = held(&lock, pair).unwrap().unwrap();
        assert!(current && recorded.serial() == SERIAL);
        drop(lock);
        planted(&host, "nvme1", recorded.bdf(), SERIAL, EBS);
        planted(&host, "nvme2", OTHER_BDF, OTHER_SERIAL, EBS);
        let restored = on_driver(&host, recorded.bdf(), driver);
        let untouched = on_driver(&host, OTHER_BDF, "nvme");
        Self {
            scratch,
            state,
            host,
            mappings,
            recorded,
            restored,
            untouched,
        }
    }

    pub(crate) fn binder(&self) -> Binder {
        Binder::new(self.host.clone(), self.state.clone())
    }

    /// The bytes of a record of the other volume, written at `dir`'s mappings name.
    fn other_at(&self, dir: &std::path::Path) -> Vec<u8> {
        std::fs::create_dir_all(dir).unwrap();
        let other = self.mappings.swapped(OTHER_SERIAL, OTHER_BDF);
        other.write(dir);
        std::fs::read(mappings_path(dir)).unwrap()
    }

    pub(crate) fn overrides(&self) -> (String, String) {
        let read = |path: &PathBuf| std::fs::read_to_string(path).unwrap();
        (read(&self.restored), read(&self.untouched))
    }

    pub(crate) fn record(&self) -> Option<Vec<u8>> {
        std::fs::read(mappings_path(&self.state)).ok()
    }
}

pub(crate) const UNRESTORED: &str = "(null)\n";
pub(crate) const RESTORED: &str = "\n";

fn names(entries: &[&str]) -> Vec<std::ffi::OsString> {
    entries.iter().map(std::ffi::OsString::from).collect()
}

fn overrides(restored: &str, untouched: &str) -> (String, String) {
    (restored.to_owned(), untouched.to_owned())
}

/// A second cell command finds the owner lock taken at every record step of a release, from the write of the handoff copy behind the admission to the sync behind the removal of the cell's record, so its release and its bind are refused and the record stands as admitted until the release removes it.
#[test]
fn a_second_writer_is_held_out_from_the_release_s_admission_to_the_removal_of_the_record() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let (binder, second) = (bound.binder(), bound.binder());
    let manifest = bound.mappings.manifest();
    let admitted = bound.record();
    let (state, path) = (bound.state.clone(), mappings_path(&bound.state));
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let noted = seen.clone();
    let observe = move |step: RecordStep| {
        let free = OwnerLock::acquire(&state).is_ok();
        let refused = (!free).then(|| {
            let released = second.release(SERIAL, None);
            let bound = second.bind(OTHER_SERIAL, &manifest, false);
            (released, bound.map_err(|unbound| unbound.why))
        });
        let copy = std::fs::read(mappings_path(&state.join(HANDOFF))).ok();
        let record = std::fs::read(&path).ok();
        noted.borrow_mut().push((step, refused, record, copy));
    };
    let release = || freed(|| binder.release(SERIAL, None));
    let (released, reached) = scripted(Vec::new(), Box::new(observe), release);
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    let seen = seen.take();
    assert_eq!(seen.len(), reached.len());
    for (step, refused, _, _) in &seen {
        let Some((released, bound)) = refused else {
            panic!("the owner lock was free at {step:?}");
        };
        let held = Err("release: the owner lock: WouldBlock".to_owned());
        assert_eq!(*released, held, "{step:?}");
        assert!(
            matches!(bound, Err(why) if why.starts_with("Lock(")),
            "{step:?}: {bound:?}"
        );
    }
    let unlinks: Vec<usize> = (seen.iter().enumerate())
        .filter_map(|(at, seen)| (seen.0 == RecordStep::Unlink).then_some(at))
        .collect();
    let &[product, cell] = unlinks.as_slice() else {
        panic!("the product's unlink and the cell's: {reached:?}");
    };
    assert!(product > 0, "{reached:?}");
    assert!(seen[..=cell].iter().all(|seen| seen.2 == admitted));
    assert_eq!(seen[product].3, admitted);
    let gone =
        |seen: &(_, _, Option<Vec<u8>>, Option<Vec<u8>>)| seen.2.is_none() && seen.3.is_none();
    assert!(cell + 1 < seen.len() && seen[cell + 1..].iter().all(gone));
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

/// A record that a writer without the owner lock puts at the mappings name behind the admission is not released: the product restores the admitted volume from the handoff copy, and the release refuses the file by its state and leaves it in place. A record removed behind the admission is refused as unread.
#[test]
fn a_record_put_at_the_mappings_name_behind_the_admission_is_refused_and_stands_unreleased() {
    let _quiet = spawn_quiet();
    for at_the_product_s_unlink in [false, true] {
        let bound = Bound::on("nvme");
        let aside = bound.scratch.path().join("aside");
        let other = bound.other_at(&aside);
        let (staged, target) = (mappings_path(&aside), mappings_path(&bound.state));
        let mut pending = true;
        let observe = move |step: RecordStep| {
            if pending && (!at_the_product_s_unlink || step == RecordStep::Unlink) {
                std::fs::rename(&staged, &target).unwrap();
                pending = false;
            }
        };
        let binder = bound.binder();
        let release = || freed(|| binder.release(SERIAL, None));
        let (released, reached) = scripted(Vec::new(), Box::new(observe), release);
        let replaced = "release: the mappings file: mappings-replaced".to_owned();
        assert_eq!(released, Err(replaced), "{reached:?}");
        assert_eq!(bound.record(), Some(other));
        assert_eq!(listing(&bound.state), names(&["bind.lock", "mappings"]));
        assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
        let unlinks = (reached.iter()).filter(|(step, _)| *step == RecordStep::Unlink);
        assert_eq!(unlinks.count(), 1, "{reached:?}");
        drop(locked(&bound.state));
    }

    let bound = Bound::on("nvme");
    let (binder, target) = (bound.binder(), mappings_path(&bound.state));
    let observe = move |step: RecordStep| {
        if step == RecordStep::Unlink {
            std::fs::remove_file(&target).unwrap();
        }
    };
    let release = || freed(|| binder.release(SERIAL, None));
    let (released, _) = scripted(Vec::new(), Box::new(observe), release);
    let unread = released.unwrap_err();
    assert!(
        unread.starts_with("release: the mappings file: unread, "),
        "{unread}"
    );
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
}

/// A release that the product refuses, or whose handoff copy is not written, leaves the record, the device and the state directory as they stood and frees the owner lock. A failed unlink of the copy keeps the record behind the restore, and a failed sync behind that unlink removes it, as the product's release does with its own record.
#[test]
fn a_refused_release_leaves_the_record_in_place_the_handoff_removed_and_the_owner_lock_free() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("uio_pci_generic");
    let before = (bound.record(), listing(&bound.state));
    let refused = freed(|| bound.binder().release(SERIAL, None)).unwrap_err();
    assert!(refused.starts_with("release: NotRecorded("), "{refused}");
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));

    let failing = |outcomes: Vec<(RecordStep, Scripted)>| {
        let bound = Bound::on("nvme");
        let binder = bound.binder();
        let release = || freed(|| binder.release(SERIAL, None));
        let (released, _) = scripted(outcomes, Box::new(|_| {}), release);
        drop(locked(&bound.state));
        let left = (bound.record() == before.0, listing(&bound.state));
        (released.unwrap_err(), left, bound.overrides())
    };
    let denied = Scripted::Errno(libc::EACCES);
    let (refused, left, devices) = failing(vec![(RecordStep::Rename, denied)]);
    assert_eq!(refused, "release: the handoff directory: PermissionDenied");
    assert_eq!(left, (true, before.1.clone()));
    assert_eq!(devices, overrides(UNRESTORED, UNRESTORED));

    let foreign = Bound::on("nvme");
    let kept = foreign.state.join(HANDOFF).join("kept");
    let entered = move |step: RecordStep| {
        if step == RecordStep::Rename {
            std::fs::write(&kept, "").unwrap();
        }
    };
    let binder = foreign.binder();
    let release = || freed(|| binder.release(SERIAL, None));
    let unwritten = vec![(RecordStep::Rename, denied)];
    let (released, _) = scripted(unwritten, Box::new(entered), release);
    let standing =
        "release: the handoff directory: PermissionDenied, and its removal: DirectoryNotEmpty";
    assert_eq!(released, Err(standing.to_owned()));
    assert_eq!(foreign.record(), before.0);
    let left = names(&["kept", "mappings.tmp"]);
    assert_eq!(listing(&foreign.state.join(HANDOFF)), left);
    assert_eq!(foreign.overrides(), overrides(UNRESTORED, UNRESTORED));

    let (refused, left, devices) = failing(vec![(RecordStep::Unlink, denied)]);
    assert!(
        refused.starts_with("release: mappings failed: "),
        "{refused}"
    );
    assert_eq!(left, (true, before.1.clone()));
    assert_eq!(devices, overrides(RESTORED, UNRESTORED));

    let sync = RecordStep::DirectorySync;
    let unsynced = vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];
    let (refused, left, devices) = failing(unsynced);
    assert!(
        refused.starts_with("release: mappings failed: "),
        "{refused}"
    );
    assert_eq!(left, (false, names(&["bind.lock"])));
    assert_eq!(devices, overrides(RESTORED, UNRESTORED));
}

/// A run cut inside the product's release leaves the handoff directory beside the standing record and frees the owner lock. The next release removes that directory with whatever copy it holds and releases the record it admits itself. A handoff name that holds another entry, or that is no directory, refuses the release with every file in place. An entry that enters the directory during the product's release stays, and the release names the directory behind the restore and the record's removal.
#[test]
fn a_handoff_directory_of_a_cut_run_is_removed_by_the_next_release_and_a_foreign_one_refuses_it() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let handoff = bound.state.join(HANDOFF);
    let admitted = bound.record();
    let binder = bound.binder();
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let at_the_unlink = |step| assert!(step != RecordStep::Unlink, "the run is cut");
        let release = || freed(|| binder.release(SERIAL, None));
        scripted(Vec::new(), Box::new(at_the_unlink), release)
    }));
    assert!(cut.is_err());
    SCRIPT.with(|slot| slot.borrow_mut().take());
    drop(locked(&bound.state));
    assert_eq!(listing(&handoff), names(&["bind.lock", "mappings"]));
    assert_eq!(std::fs::read(mappings_path(&handoff)).ok(), admitted);
    assert_eq!(bound.record(), admitted);
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));

    std::fs::write(&bound.restored, UNRESTORED).unwrap();
    bound.other_at(&handoff);
    written(handoff.join("mappings.tmp"), "");
    let released = freed(|| binder.release(SERIAL, None));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));

    let bound = Bound::on("nvme");
    let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
    std::fs::create_dir(&handoff).unwrap();
    let mode = |mode| std::fs::set_permissions(&handoff, PermissionsExt::from_mode(mode)).unwrap();
    mode(0o700);
    let foreign = bound.other_at(&handoff);
    let others = ["bind.lock", "kept", "mappings.tmp"];
    for name in others {
        written(handoff.join(name), name);
    }
    let before = (bound.record(), listing(&bound.state));
    let stands = |refusal: &str, entries: &[&str]| {
        let refused = freed(|| binder.release(SERIAL, None));
        assert_eq!(
            refused,
            Err(format!("release: the handoff directory: {refusal}"))
        );
        assert_eq!((bound.record(), listing(&bound.state)), before);
        assert_eq!(listing(&handoff), names(entries), "{refusal}");
        assert_eq!(std::fs::read(mappings_path(&handoff)).unwrap(), foreign);
        let lock = std::fs::read(handoff.join("bind.lock")).unwrap();
        assert_eq!(lock, b"bind.lock", "{refusal}");
        assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
        drop(locked(&bound.state));
    };
    let all = ["bind.lock", "kept", "mappings", "mappings.tmp"];
    stands("DirectoryNotEmpty", &all);
    std::fs::remove_file(handoff.join("kept")).unwrap();
    std::fs::remove_file(handoff.join("mappings.tmp")).unwrap();
    std::fs::create_dir(handoff.join("mappings.tmp")).unwrap();
    let own = ["bind.lock", "mappings", "mappings.tmp"];
    stands("IsADirectory", &own);
    std::fs::remove_dir(handoff.join("mappings.tmp")).unwrap();
    written(handoff.join("mappings.tmp"), "");
    mode(0o750);
    stands("PermissionDenied", &own);
    mode(0o700);
    let cleared = |mounted: Result<bool, io::ErrorKind>| {
        let mounted = |_: &std::fs::File| mounted.map_err(io::Error::from);
        let kind = handoff_cleared_with(&handoff, &mounted).map_err(|error| error.kind());
        assert_eq!(listing(&handoff), names(&own), "{kind:?}");
        kind
    };
    assert_eq!(cleared(Ok(true)), Err(io::ErrorKind::ResourceBusy));
    let unread = io::ErrorKind::Unsupported;
    assert_eq!(cleared(Err(unread)), Err(unread));
    let unmounted = handoff_cleared_with(&handoff, &|_| Ok(false));
    assert!(unmounted.is_ok() && !handoff.exists(), "{unmounted:?}");

    let aside = bound.scratch.path().join("aside");
    let other = bound.other_at(&aside);
    symlink(&aside, &handoff).unwrap();
    let refused = freed(|| binder.release(SERIAL, None));
    let linked = "release: the handoff directory: NotADirectory".to_owned();
    assert_eq!(refused, Err(linked));
    assert!(std::fs::symlink_metadata(&handoff).unwrap().is_symlink());
    assert_eq!(std::fs::read(mappings_path(&aside)).unwrap(), other);
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));

    std::fs::remove_file(&handoff).unwrap();
    let kept = handoff.join("kept");
    let entered = move |step: RecordStep| {
        if step == RecordStep::Unlink && !kept.exists() {
            std::fs::write(&kept, "").unwrap();
        }
    };
    let release = || freed(|| binder.release(SERIAL, None));
    let (released, _) = scripted(Vec::new(), Box::new(entered), release);
    let standing =
        "release: the handoff directory behind the product's release: DirectoryNotEmpty".to_owned();
    assert_eq!(released, Err(standing));
    assert_eq!(bound.record(), None);
    assert_eq!(listing(&handoff), names(&["bind.lock", "kept"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

/// Both forms release through one text. The product's release is called once in each file, on the handoff directory, between the admission and the removal of the cell's record, and the owner lock taken ahead of the admission is the one both of those read through.
#[test]
fn the_release_of_either_form_runs_the_product_s_release_on_the_handoff_under_one_lock_tenure() {
    fn between<'s>(source: &'s str, from: &str, to: &str) -> &'s str {
        let start = source.find(from).unwrap_or_else(|| panic!("{from}"));
        let length = source[start..].find(to).unwrap_or_else(|| panic!("{to}"));
        &source[start..start + length + to.len()]
    }
    let release = |source| between(source, "    pub(crate) fn release(\n", "\n    }\n}\n");
    let helpers = |source| between(source, "fn admitted_record(\n", "\npub(crate) fn reusable(");
    let (built, start) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    assert_eq!(release(built), release(start));
    assert_eq!(helpers(built), helpers(start));
    let cleared = |source| between(source, "pub(crate) fn cleared(", "\n}\n");
    assert_eq!(cleared(built), cleared(start));
    assert!(cleared(built).contains("(step: Binding, lock: &OwnerLock)"));
    assert!(cleared(built).contains("Mappings::discard(&bind::mappings_path(lock.0.state_dir()))"));
    let order = [
        "let lock = OwnerLock::acquire(&self.state_dir)",
        "self.release_under(lock, serial, whole)",
        "pub(crate) fn release_under(\n        &self,\n        lock: OwnerLock,",
        "marked(&self.state_dir, &boot)",
        "admitted_record(&lock, (&instance, &boot), serial, whole)",
        "let live = (self.host.shown(serial))",
        "if live.is_some_and(|live| !live.sits_at(&admitted)) {",
        "let dir = handed(&lock, &record)",
        "let restoring = Restoring::of(&self.host, &admitted)",
        "self.product_at(dir.clone(), restoring).release(&[])",
        "discarded(&lock, &record)",
        "handoff_cleared(&dir)",
    ];
    for source in [built, start] {
        let release = release(source);
        let mut rest = release;
        for step in order {
            let at = rest.find(step).unwrap_or_else(|| panic!("{step}"));
            rest = &rest[at + step.len()..];
        }
        assert_eq!(release.matches("let lock").count(), 1);
        assert_eq!(release.matches("drop(").count(), 0);
        assert_eq!(source.matches(".release(&[])").count(), 1);
        assert_eq!(source.matches("bind::Binder {").count(), 1);
        assert_eq!(source.matches("product_at(").count(), 2);
        assert_eq!(source.matches("fn product_at<K: Kernel>(").count(), 1);
        assert_eq!(
            source
                .matches("product_at(self.state_dir.clone(), SysfsKernel)).bind(")
                .count(),
            1
        );
        let helpers = helpers(source);
        let writers = ["Mappings::discard(", ".write(&bind::mappings_path("];
        for writer in writers {
            assert_eq!(helpers.matches(writer).count(), 1, "{writer}");
        }
        assert!(helpers.contains("lock.0.state_dir().join(HANDOFF)"));
        assert_eq!(
            source
                .matches("nvme.original_driver != KERNEL_DRIVER")
                .count(),
            1
        );
        assert!(helpers.contains("Ok(standing) if standing == *record => {}"));
        assert!(helpers.contains("Ok(_) => return Err("));
    }
}

#[test]
fn a_bind_that_moved_the_controller_is_released_by_the_record_it_wrote_and_not_the_stale_one() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let binder = bound.binder();
    let stale = moved(&bound.recorded, "0000:00:1d.0");
    let admitted = Device {
        serial: SERIAL.to_owned(),
        namespace: "nvme1n1".to_owned(),
        size: stale.capacity(),
        step: Binding::RemoveThenBind,
        resolved: Some(controller_of(&stale, (stale.nsid(), stale.capacity()))),
        bound: Some(stale),
        boot: BOOT.to_owned(),
    };
    let (why, standing) = as_admitted(&admitted, bound.recorded.clone()).unwrap_err();
    assert_eq!(
        standing,
        Standing::Misbound(Box::new(bound.recorded.clone()))
    );
    let before = (bound.record(), listing(&bound.state));

    let label = |released: Result<Recorded, String>| released.map(|_| "released".to_owned());
    let by_stale = handed_back(standing.clone(), |_| {
        label(freed(|| binder.release(SERIAL, admitted.bound.as_ref())))
    });
    let refusal = "release: the mappings file: mappings-volume";
    assert_eq!(by_stale, Err(refusal.to_owned()));
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    assert_eq!((bound.record(), listing(&bound.state)), before);
    let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let inputs = inputs(&bound.state);
    let end = ended((&inputs, "ebs"), Err(why), by_stale, unjudged, provenance());
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["release"], refusal);
    assert!(end.record["kernel_read"].is_null());

    assert_eq!(held_to(admitted.step, admitted.bound.as_ref(), None), None);
    let cleanup = |wrote: Option<&Recorded>| {
        let whole = held_to(admitted.step, admitted.bound.as_ref(), wrote);
        assert_eq!(whole, Some(&bound.recorded));
        label(freed(|| binder.release(SERIAL, whole)))
    };
    planted(&bound.host, "nvme3", "0000:00:1d.0", SERIAL, EBS);
    let third = on_driver(&bound.host, "0000:00:1d.0", "nvme");
    bound
        .mappings
        .swapped(SERIAL, "0000:00:1d.0")
        .write(&bound.state);
    let replaced = (bound.record(), listing(&bound.state));
    assert_ne!(replaced, before);
    let by_other = handed_back(standing.clone(), cleanup);
    assert_eq!(by_other, Err(refusal.to_owned()));
    assert_eq!((bound.record(), listing(&bound.state)), replaced);
    assert_eq!(std::fs::read_to_string(&third).unwrap(), UNRESTORED);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));

    bound.mappings.write(&bound.state);
    let twice = handed_back(standing.clone(), cleanup);
    let duplicate = "release: the admitted serial: Duplicate";
    assert_eq!(twice, Err(duplicate.to_owned()));
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));
    stated(&bound.host, "nvme3", THIRD_SERIAL);
    let by_wrote = handed_back(standing, cleanup);
    assert_eq!(by_wrote, Ok("released".to_owned()));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    assert_eq!(bound.record(), None);
    drop(locked(&bound.state));
}

#[test]
fn a_record_left_over_a_restored_controller_is_refused_at_the_admission_and_removed_by_the_next_release()
 {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
    let admitted = bound.record();
    let unlinks = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = unlinks.clone();
    let at_the_record = move |step| {
        if step == RecordStep::Unlink {
            counted.set(counted.get() + 1);
            assert!(counted.get() < 2, "the run is cut");
        }
    };
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let release = || freed(|| binder.release(SERIAL, None));
        scripted(Vec::new(), Box::new(at_the_record), release)
    }));
    assert!(cut.is_err() && unlinks.get() == 2);
    SCRIPT.with(|slot| slot.borrow_mut().take());
    drop(locked(&bound.state));
    assert_eq!(listing(&handoff), names(&["bind.lock"]));
    assert_eq!(bound.record(), admitted);
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));

    let before = listing(&bound.state);
    let inputs = named(&inputs(&bound.state), "nvme1n1");
    let lock = locked(&bound.state);
    let refused = probed(&inputs.base(), &bound.host, &lock);
    drop(lock);
    let live = "nvme1n1 is a live node beside the bound volume";
    assert_eq!(refused, Err(live.to_owned()));
    let renumbered = named(&inputs, "nvme7n1");
    let lock = locked(&bound.state);
    let refused = probed(&renumbered.base(), &bound.host, &lock);
    drop(lock);
    let off = format!(
        "the recorded controller {} is off vfio-pci beside the bound volume",
        bound.recorded.bdf()
    );
    assert_eq!(refused, Err(off));
    assert_eq!((bound.record(), listing(&bound.state)), (admitted, before));

    let released = freed(|| binder.release(SERIAL, None));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(listing(&bound.state), names(&["bind.lock"]));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

#[test]
fn a_release_refuses_a_record_with_an_eni_and_removes_a_fifo_a_cut_run_left_at_the_handoff_copy() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let binder = bound.binder();
    bound.mappings.with_eni().write(&bound.state);
    let before = (bound.record(), listing(&bound.state));
    let refused = freed(|| binder.release(SERIAL, None));
    let refusal = "release: the mappings file: mappings";
    assert_eq!(refused, Err(refusal.to_owned()));
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));

    bound.mappings.write(&bound.state);
    let handoff = bound.state.join(HANDOFF);
    std::fs::create_dir(&handoff).unwrap();
    std::fs::set_permissions(&handoff, PermissionsExt::from_mode(0o700)).unwrap();
    let name = mappings_path(&handoff)
        .into_os_string()
        .into_encoded_bytes();
    let name = std::ffi::CString::new(name).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let released = freed(|| binder.release(SERIAL, None));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    assert_eq!(bound.record(), None);
    assert!(!handoff.exists());
    drop(locked(&bound.state));
}

#[test]
fn a_record_that_restores_to_another_driver_than_the_kernel_s_is_refused_and_stands_unreleased() {
    let _quiet = spawn_quiet();
    let refusal = "the mappings file records another original driver than nvme".to_owned();
    for check in [Check::Current, Check::Boot] {
        let forged = Record::sample().restored_to("vfio-pci");
        assert_eq!(forged.standing(check), Err(refusal.clone()));
    }
    let bound = Bound::on("vfio-pci");
    bound.mappings.restored_to("vfio-pci").write(&bound.state);
    let before = (bound.record(), listing(&bound.state));
    let lock = locked(&bound.state);
    assert_eq!(held(&lock, bound.mappings.pair()), Err(refusal));
    drop(lock);
    let refused = freed(|| bound.binder().release(SERIAL, None));
    assert_eq!(
        refused,
        Err("release: the mappings file: mappings".to_owned())
    );
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

#[test]
fn a_release_under_a_stop_mark_of_this_boot_is_refused_with_the_mark_the_record_and_the_device_as_they_stood()
 {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let binder = bound.binder();
    let (_, boot) = bound.mappings.pair();
    let marker = bound.state.join("cell-unstopped");
    let rows = [
        (boot, "release: a driver's stop was unproven in this boot"),
        (
            "a mark of no boot",
            "release: cell-unstopped holds no boot's id",
        ),
    ];
    for (mark, refusal) in rows {
        std::fs::write(&marker, mark).unwrap();
        let before = (bound.record(), listing(&bound.state));
        let refused = freed(|| binder.release(SERIAL, Some(&bound.recorded))).unwrap_err();
        assert!(refused.starts_with(refusal), "{refused}");
        assert!(refused.contains("reboot the host before the next bind"));
        assert_eq!((bound.record(), listing(&bound.state)), before, "{mark}");
        assert_eq!(std::fs::read(&marker).unwrap(), mark.as_bytes());
        assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
        drop(locked(&bound.state));
    }
    assert_ne!(boot, BOOT);
    std::fs::write(&marker, BOOT).unwrap();
    let released = freed(|| binder.release(SERIAL, Some(&bound.recorded)));
    assert_eq!(released.as_ref(), Ok(&bound.recorded));
    assert_eq!(std::fs::read(&marker).unwrap(), BOOT.as_bytes());
    assert_eq!(
        listing(&bound.state),
        names(&["bind.lock", "cell-unstopped"])
    );
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
    drop(locked(&bound.state));
}

#[test]
fn recorded_serial_reads_a_record_of_format_3_and_of_this_form_s_writer_and_refuses_a_broken_one() {
    let scratch = Scratch::new();
    let state = scratch.path();
    let read = || super::binding::recorded_serial(state);
    assert_eq!(read(), Ok(None));
    Record::sample().write(state);
    assert_eq!(read(), Ok(Some(SERIAL.to_owned())));
    let format_3 = [
        "format=3",
        "instance=i-0123456789abcdef0",
        "boot=6f2a9a1c-0000-4000-8000-000000000001",
        "wc.kernel=6.1.0-wc",
        &format!("wc.config_sha256={}", "aa".repeat(32)),
        "wc.patch=wc-1",
        &format!(
            "wc.modules=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1",
            "bb".repeat(32)
        ),
        "nvme.volume=vol-0123456789abcdef0",
        "nvme.bdf=0000:00:1f.0",
        "nvme.nsid=1",
        "nvme.sector_size=512",
        "nvme.capacity=68719476736",
        "nvme.original_driver=nvme",
        "nvme.original_override=",
    ]
    .map(|line| format!("{line}\n"))
    .concat();
    let path = mappings_path(state);
    std::fs::write(&path, &format_3).unwrap();
    assert_eq!(read(), Ok(Some(SERIAL.to_owned())));
    let module = format!(
        "vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1",
        "bb".repeat(32)
    );
    let listed = format!("wc.modules={module}\n");
    let two = format!(
        "wc.modules={module};{}\n",
        module.replace("vfio_pci:", "vfio:")
    );
    for modules in ["wc.modules=\n", two.as_str()] {
        std::fs::write(&path, format_3.replace(&listed, modules)).unwrap();
        assert_eq!(read(), Ok(Some(SERIAL.to_owned())), "{modules}");
    }
    let base = super::exercise_tests::base(state);
    let identity = super::record::identity(&base, SERIAL, "nvme1n1");
    super::state::publish(state, super::record::IDENTITY, identity.as_bytes()).unwrap();
    let held = || super::exercise::serial_held(state, &base);
    std::fs::write(&path, &format_3).unwrap();
    assert_eq!(held().as_deref(), Ok(SERIAL));
    let unsigned = module.replace(":4C1D2E3F4A5B6C7D8E9F0A1", "");
    let dashed = module.replace("vfio_pci:", "vfio-pci:");
    let trailed = format!("{module};");
    let drivers = ["vfio-pci", "Nvme", "nvme0", "nvm", "nvme-"];
    let refused = [unsigned.as_str(), dashed.as_str(), trailed.as_str()]
        .map(|modules| ("wc.modules", module.as_str(), modules))
        .into_iter()
        .chain(drivers.map(|driver| ("nvme.original_driver", "nvme", driver)));
    for (key, valid, value) in refused {
        let text = format_3.replace(&format!("{key}={valid}\n"), &format!("{key}={value}\n"));
        assert_ne!(text, format_3, "{key}={value}");
        std::fs::write(&path, &text).unwrap();
        let refusal = Record::refusal_of_format_3(key, value);
        assert_eq!(held(), Err(refusal), "{key}={value}");
    }
    let broken = [
        format_3.replace(":4C1D2E3F4A5B6C7D8E9F0A1", ""),
        format_3.replace("wc.modules=vfio_pci:", "wc.modules=vfio-pci:"),
        format_3.replace(&listed, &format!("wc.modules={module};\n")),
        format_3.replace("nvme.original_driver=nvme", "nvme.original_driver=vfio-pci"),
        format!("{format_3}nvme.bdf=0000:00:1e.0\n"),
        format!("{format_3}nvme.serial={SERIAL}\n"),
        format_3.replace("nvme.capacity=68719476736\n", ""),
        format_3.replace("vol-0123456789abcdef0", "vol-x"),
        format!("{format_3}eni.id=eni-0123456789abcdef0\n"),
        format_3.replace("nvme.nsid=1", "nvme.nsid=one"),
        format_3.replace("nvme.bdf=0000:00:1f.0", "nvme.bdf=0000:00:1F.0"),
        format_3.replace("nvme.original_driver=nvme", "nvme.original_driver="),
        format_3.replace("instance=i-0123456789abcdef0\n", ""),
        format_3.replace("nvme.capacity=68719476736", "nvme.capacity=68719476736=0"),
    ];
    for text in broken {
        std::fs::write(&path, &text).unwrap();
        assert!(read().is_err(), "{text}");
    }
    Record::sample().with_eni().write(state);
    assert!(read().is_err(), "a record with a volume and an ENI");
    Record::sample().with_eni().without_volume().write(state);
    assert!(read().is_err(), "a record with no volume");
    let refusal = |why: &str| Err(format!("the mappings file records {why}"));
    if let Some(forged) = Record::sample().restated(OTHER_SERIAL) {
        forged.write(state);
        assert_eq!(read(), refusal("a serial of another volume ID"));
    }
    if let Some(local) = Record::sample().of_another_kind() {
        local.write(state);
        assert_eq!(read(), refusal("a device of another kind"));
    }
    Record::sample().restored_to("vfio-pci").write(state);
    assert_eq!(read(), refusal("another original driver than nvme"));
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(read().is_err(), "a directory at the record's path");
}

pub(crate) fn restated(path: &std::path::Path, field: &str, value: &str) {
    let text = std::fs::read_to_string(path).unwrap();
    let own = |line: &str| line.split_once('=').is_some_and(|(name, _)| name == field);
    let stood: Vec<&str> = text.lines().filter(|line| own(line)).collect();
    let restated = format!("{field}={value}");
    assert_eq!(stood.len(), 1, "{field}: {text}");
    assert_ne!(stood[0], restated, "{field}");
    let lines = text.lines().map(|line| match own(line) {
        true => restated.as_str(),
        false => line,
    });
    let lines: Vec<&str> = lines.collect();
    std::fs::write(path, format!("{}\n", lines.join("\n"))).unwrap();
}

#[test]
fn a_handoff_copy_replaced_or_removed_ahead_of_the_product_s_read_keeps_the_record_and_restores_nothing_by_the_copy()
 {
    #[derive(Clone, Copy)]
    enum Swap {
        Directory,
        Copy,
        Fields(&'static [(&'static str, &'static str)]),
    }
    let _quiet = spawn_quiet();
    let elsewhere = "release: override failed: the write names another address than the record's";
    let unfit = "release: override failed: the override does not fit the driver link of the recorded address";
    let rows = [
        (
            "the directory removed",
            Swap::Directory,
            "release: Lock(",
            "nvme",
        ),
        ("the copy removed", Swap::Copy, "release: Mappings(", "nvme"),
        (
            "another address",
            Swap::Fields(&[("nvme.bdf", OTHER_BDF)]),
            elsewhere,
            "nvme",
        ),
        (
            "another address under the recorded address as its override",
            Swap::Fields(&[("nvme.bdf", OTHER_BDF), ("nvme.original_override", BDF)]),
            elsewhere,
            "nvme",
        ),
        (
            "another override",
            Swap::Fields(&[("nvme.original_override", "pci-stub")]),
            unfit,
            "nvme",
        ),
        (
            "another original driver, which holds the function",
            Swap::Fields(&[("nvme.original_driver", "uio_pci_generic")]),
            unfit,
            "uio_pci_generic",
        ),
        (
            "another original driver, which holds the function, with the kernel driver's name as its override",
            Swap::Fields(&[
                ("nvme.original_driver", "uio_pci_generic"),
                ("nvme.original_override", "nvme"),
            ]),
            unfit,
            "uio_pci_generic",
        ),
    ];
    for (row, swap, why, driver) in rows {
        let bound = Bound::on(driver);
        let (handoff, binder) = (bound.state.join(HANDOFF), bound.binder());
        let aside = bound.scratch.path().join("aside");
        let staged = mappings_path(&aside);
        if let Swap::Fields(fields) = swap {
            std::fs::create_dir(&aside).unwrap();
            bound.mappings.write(&aside);
            for (field, value) in fields {
                restated(&staged, field, value);
            }
        }
        let links = [&bound.restored, &bound.untouched].map(|path| path.with_file_name("driver"));
        let stood = || {
            let links = links.each_ref().map(|link| std::fs::read_link(link).ok());
            (bound.record(), listing(&bound.state), links)
        };
        let before = stood();
        let mut pending = true;
        let swapped = move |step: RecordStep| {
            let copy = mappings_path(&handoff);
            if pending && step == RecordStep::DirectorySync && copy.exists() {
                match swap {
                    Swap::Directory => std::fs::remove_dir_all(&handoff).unwrap(),
                    Swap::Copy => std::fs::remove_file(&copy).unwrap(),
                    Swap::Fields(_) => std::fs::rename(&staged, &copy).unwrap(),
                }
                pending = false;
            }
        };
        let release = || freed(|| binder.release(SERIAL, None));
        let (released, _) = scripted(Vec::new(), Box::new(swapped), release);
        let refused = released.expect_err(row);
        assert!(refused.starts_with(why), "{row}: {refused}");
        assert_eq!(stood(), before, "{row}");
        assert_eq!(
            bound.overrides(),
            overrides(UNRESTORED, UNRESTORED),
            "{row}"
        );
        drop(locked(&bound.state));
        std::fs::remove_file(&links[0]).unwrap();
        symlink(bound.host.sys().join("bus/pci/drivers/nvme"), &links[0]).unwrap();
        let released = freed(|| binder.release(SERIAL, None));
        assert_eq!(released.as_ref(), Ok(&bound.recorded), "{row}");
        assert_eq!(bound.record(), None, "{row}");
        assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED), "{row}");
        drop(locked(&bound.state));
    }

    let moved = Bound::on("vfio-pci");
    let record = moved.record();
    let refused = through_a_release_from_vfio(&moved, "pci-stub").unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
    assert_eq!(format!("release: override failed: {refused}"), unfit);
    assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED));
    let link = std::fs::read_link(moved.restored.with_file_name("driver")).unwrap();
    assert_eq!(link.file_name(), Some("nvme".as_ref()));
    assert!(record.is_some() && moved.record() == record);
}

#[test]
fn a_record_whose_serial_names_another_volume_than_its_volume_id_is_refused_at_every_step() {
    let _quiet = spawn_quiet();
    let Some(forged) = Record::sample().restated(OTHER_SERIAL) else {
        return;
    };
    let refusal = "the mappings file records a serial of another volume ID".to_owned();
    for check in [Check::Current, Check::Boot] {
        assert_eq!(forged.standing(check), Err(refusal.clone()));
    }
    let bound = Bound::on("nvme");
    let forged = bound.mappings.restated(OTHER_SERIAL).unwrap();
    forged.write(&bound.state);
    let before = (bound.record(), listing(&bound.state));
    let inputs = named(&inputs(&bound.state), "nvme2n1");
    let lock = locked(&bound.state);
    assert_eq!(held(&lock, forged.pair()), Err(refusal.clone()));
    let unattached = admitted_volume(&lock, forged.pair(), OTHER_SERIAL, None);
    assert_eq!(unattached, Err(Refused::new("mappings")));
    assert_eq!(
        probed(&inputs.base(), &bound.host, &lock),
        Err(refusal.clone())
    );
    drop(lock);
    let binder = bound.binder();
    for serial in [SERIAL, OTHER_SERIAL] {
        let unreleased = freed(|| binder.release(serial, None));
        let unadmitted = "release: the mappings file: mappings".to_owned();
        assert_eq!(unreleased, Err(unadmitted), "{serial}");
    }
    assert_eq!((bound.record(), listing(&bound.state)), before);
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));

    let later = made_host(bound.scratch.path(), forged.pair().0, BOOT);
    assert_ne!(forged.pair().1, BOOT);
    let lock = locked(&bound.state);
    assert_eq!(probed(&inputs.base(), &later, &lock), Err(refusal));
    drop(lock);
    assert_eq!((bound.record(), listing(&bound.state)), before);
}

/// A valid boot ID from another boot marks the record stale and permits `RemoveThenBind` on the kernel driver. An empty or malformed ID invalidates the record: read, probe, admission, and release reject it and preserve the record bytes, state directory listing, driver link, and both overrides.
#[test]
fn a_record_of_a_malformed_or_empty_boot_id_is_refused_and_stands_with_its_volume_unmoved() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    let pair = bound.mappings.pair();
    let base = named(&inputs(&bound.state), "nvme1n1").base();
    let binder = bound.binder();
    let link = bound.restored.with_file_name("driver");
    let unmoved = || {
        let driver = std::fs::read_link(&link).unwrap();
        let state = (bound.record(), listing(&bound.state));
        (state, driver, bound.overrides())
    };
    let damaged = [
        "",
        "6f2a9a1c-0000-4000-8000-00000000000",
        "6F2A9A1C-0000-4000-8000-000000000009",
        "6f2a9a1c000040008000000000000009",
    ];
    for boot in damaged {
        bound.mappings.write(&bound.state);
        rebooted(&bound.state, boot);
        let before = unmoved();
        let lock = locked(&bound.state);
        let unread = held(&lock, pair).unwrap_err();
        assert!(
            unread.starts_with("the mappings file: "),
            "{boot:?}: {unread}"
        );
        assert_eq!(probed(&base, &bound.host, &lock), Err(unread), "{boot:?}");
        let admitted = admitted_volume(&lock, pair, SERIAL, None);
        assert_eq!(admitted, Err(Refused::new("mappings")), "{boot:?}");
        drop(lock);
        let released = freed(|| binder.release(SERIAL, None));
        let refused = "release: the mappings file: mappings".to_owned();
        assert_eq!(released, Err(refused), "{boot:?}");
        assert_eq!(unmoved(), before, "{boot:?}");
    }
    bound.mappings.write(&bound.state);
    rebooted(&bound.state, "6f2a9a1c-0000-4000-8000-000000000009");
    let lock = locked(&bound.state);
    assert!(matches!(held(&lock, pair), Ok(Some((_, false)))));
    let step = probed(&base, &bound.host, &lock).map(|device| device.step);
    assert_eq!(step, Ok(Binding::RemoveThenBind));
}

#[test]
fn a_release_leaves_the_override_of_a_controller_on_the_kernel_driver_that_is_not_the_recorded_volume()
 {
    let _quiet = spawn_quiet();
    let padded = |serial: &str| format!("{serial:<20}\n");
    let (first, second) = ("class/nvme/nvme1/serial", "class/nvme/nvme2/serial");
    let held_back = "release: override failed: the recorded address holds another volume";
    let elsewhere = "release: the admitted serial resolves at another address or namespace";
    let twice = "release: the admitted serial: Duplicate";
    let rows = [
        (
            "another volume",
            held_back,
            vec![(first, padded(THIRD_SERIAL))],
        ),
        (
            "the volume elsewhere",
            elsewhere,
            vec![(first, padded(OTHER_SERIAL)), (second, padded(SERIAL))],
        ),
        ("two controllers", twice, vec![(second, padded(SERIAL))]),
        (
            "another number",
            elsewhere,
            vec![("class/nvme/nvme1/nvme1n1/nsid", "2\n".to_owned())],
        ),
        (
            "another size",
            elsewhere,
            vec![("class/nvme/nvme1/nvme1n1/size", "8\n".to_owned())],
        ),
    ];
    for (row, why, attributes) in rows {
        let bound = Bound::on("nvme");
        let binder = bound.binder();
        let sys = bound.host.sys();
        let kept: Vec<(PathBuf, String)> = (attributes.iter())
            .map(|(path, _)| {
                let path = sys.join(path);
                let text = std::fs::read_to_string(&path).unwrap();
                (path, text)
            })
            .collect();
        for (path, text) in &attributes {
            std::fs::write(sys.join(path), text).unwrap();
        }
        let before = (bound.record(), listing(&bound.state));
        let refused = freed(|| binder.release(SERIAL, Some(&bound.recorded))).unwrap_err();
        assert!(refused.starts_with(why), "{row}: {refused}");
        assert_eq!((bound.record(), listing(&bound.state)), before, "{row}");
        let unwritten = overrides(UNRESTORED, UNRESTORED);
        assert_eq!(bound.overrides(), unwritten, "{row}");
        drop(locked(&bound.state));

        for (path, text) in kept {
            std::fs::write(path, text).unwrap();
        }
        let released = freed(|| binder.release(SERIAL, Some(&bound.recorded)));
        assert_eq!(released.as_ref(), Ok(&bound.recorded), "{row}");
        assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));
        assert_eq!(bound.record(), None, "{row}");
    }
}

/// When the recorded PCI function uses `vfio-pci` or is unbound, a conflicting address, zero namespaces, or duplicate controllers block release and preserve the record bytes, state directory entries, driver links, and driver overrides. With no controller listed for the serial (`NotFound`), release proceeds to the VFIO group check or driver restoration, respectively.
#[test]
fn a_release_is_refused_where_the_admitted_serial_shows_at_another_address_than_the_record_s() {
    let _quiet = spawn_quiet();
    for driver in [Some("vfio-pci"), None] {
        let bound = Bound::on(driver.unwrap_or("nvme"));
        let binder = bound.binder();
        let links = [&bound.restored, &bound.untouched].map(|path| path.with_file_name("driver"));
        if driver.is_none() {
            std::fs::remove_file(&links[0]).unwrap();
        }
        let class = bound.host.sys().join("class/nvme");
        std::fs::remove_dir_all(class.join("nvme1")).unwrap();
        stated(&bound.host, "nvme2", SERIAL);
        let shown = bound.host.resolved(SERIAL).unwrap();
        assert_eq!(shown.bdf(), OTHER_BDF);
        let stood = || {
            let links = links.each_ref().map(|link| std::fs::read_link(link).ok());
            let state = (bound.record(), listing(&bound.state));
            (state, links, bound.overrides())
        };
        let refused_as = |why: &str| {
            let before = stood();
            for whole in [None, Some(&bound.recorded)] {
                let released = freed(|| binder.release(SERIAL, whole));
                assert_eq!(released, Err(why.to_owned()), "{driver:?}");
                assert_eq!(stood(), before, "{driver:?}: {why}");
            }
        };
        let before = stood();
        refused_as("release: the admitted serial resolves at another address or namespace");
        let kept = bound.host.sys().join("kept");
        std::fs::rename(class.join("nvme2/nvme2n1"), &kept).unwrap();
        refused_as("release: the admitted serial: Namespaces(0)");
        std::fs::rename(&kept, class.join("nvme2/nvme2n1")).unwrap();
        planted(&bound.host, "nvme3", "0000:00:1d.0", SERIAL, EBS);
        refused_as("release: the admitted serial: Duplicate");
        std::fs::remove_dir_all(class.join("nvme3")).unwrap();

        std::fs::remove_dir_all(class.join("nvme2")).unwrap();
        assert_eq!(bound.host.resolved(SERIAL), Err("NotFound".to_owned()));
        let refused = freed(|| binder.release(SERIAL, Some(&bound.recorded))).unwrap_err();
        let unfit = "release: override failed: the override does not fit the driver link of the recorded address";
        let (reached, restored) = match driver {
            Some(_) => ("release: VfioGroup(", UNRESTORED),
            None => (unfit, "nvme"),
        };
        assert!(refused.starts_with(reached), "{driver:?}: {refused}");
        let after = stood();
        assert_eq!(after.0, before.0, "{driver:?}");
        assert_eq!(after.2, overrides(restored, UNRESTORED), "{driver:?}");
    }
}

#[test]
fn a_release_writes_the_admitted_record_s_saved_override_and_its_guard_passes_no_other_value() {
    let _quiet = spawn_quiet();
    let bound = Bound::on("nvme");
    restated(
        &mappings_path(&bound.state),
        "nvme.original_override",
        "pci-stub",
    );
    let lock = locked(&bound.state);
    let (saved, current) = held(&lock, bound.mappings.pair()).unwrap().unwrap();
    assert!(current && saved != bound.recorded);
    drop(lock);
    let guard = Restoring::of(&bound.host, &saved);
    for value in [RESTORED, "nvme", "pci-stubs"] {
        let refused = guard.written(&bound.restored, value).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{value:?}");
        assert_eq!(
            bound.overrides(),
            overrides(UNRESTORED, UNRESTORED),
            "{value:?}"
        );
    }
    let binder = bound.binder();
    let released = freed(|| binder.release(SERIAL, None));
    assert_eq!(released.as_ref(), Ok(&saved));
    assert_eq!(bound.record(), None);
    assert_eq!(bound.overrides(), overrides("pci-stub", UNRESTORED));
    drop(locked(&bound.state));
}

fn through_a_release_from_vfio(moved: &Bound, last: &str) -> io::Result<()> {
    let bdf = moved.recorded.bdf();
    let link = moved.restored.with_file_name("driver");
    let files = moved.host.sys().join("bus/pci/drivers");
    let guard = Restoring::of(&moved.host, &moved.recorded);
    guard.written(&files.join("vfio-pci/unbind"), bdf).unwrap();
    std::fs::remove_file(&link).unwrap();
    guard.written(&moved.restored, "nvme").unwrap();
    guard.written(&files.join("nvme/bind"), bdf).unwrap();
    symlink("../../../../bus/pci/drivers/nvme", &link).unwrap();
    assert_eq!(moved.overrides(), overrides("nvme", UNRESTORED));
    guard.written(&moved.restored, last)
}

fn unbound_by_its_guard(moved: &Bound) -> (Restoring<'_>, PathBuf, PathBuf) {
    let drivers = moved.host.sys().join("bus/pci/drivers");
    let link = moved.restored.with_file_name("driver");
    let guard = Restoring::of(&moved.host, &moved.recorded);
    let unbind = drivers.join("vfio-pci/unbind");
    guard.written(&unbind, moved.recorded.bdf()).unwrap();
    std::fs::remove_file(&link).unwrap();
    (guard, link, drivers.join("nvme/bind"))
}

/// After its own `vfio-pci` unbind, the guard rejects `pci-stub` and restores by the admitted record only while the `driver` link is absent and its bind is pending. The guard writes the saved override only after the link identifies `nvme`. In the first row the FIFO reader creates the link before it opens `nvme/bind`, so the guard sees `nvme` when its bind write returns.
#[test]
fn a_driver_substituted_behind_the_guard_s_own_unbind_is_refused_behind_the_admitted_record_s_restore()
 {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let _quiet = spawn_quiet();
    let unfit = "the override does not fit the driver link of the recorded address";
    let untaken = format!(
        "{unfit}; the kernel driver's bind behind the guard's unbind does not show on the driver link, and the saved override stays unwritten"
    );
    let refusal = |refused: io::Error| (refused.kind(), refused.to_string());
    let unfit = (io::ErrorKind::InvalidData, unfit.to_owned());
    let absent = |path: &PathBuf| {
        let read = std::fs::symlink_metadata(path).map(drop);
        read.map_err(|error| error.kind()) == Err(io::ErrorKind::NotFound)
    };

    let moved = Bound::on("vfio-pci");
    let (record, bdf) = (moved.record(), moved.recorded.bdf());
    let (guard, link, bind) = unbound_by_its_guard(&moved);
    let mut mkfifo = std::process::Command::new("mkfifo");
    assert!(mkfifo.arg(&bind).output().unwrap().status.success());
    let returned = AtomicBool::new(false);
    let (refused, taken) = std::thread::scope(|scope| {
        let kernel = scope.spawn(|| {
            let began = Instant::now();
            let named = loop {
                if std::fs::read_to_string(&moved.restored).is_ok_and(|held| held == "nvme") {
                    break true;
                }
                if returned.load(Ordering::SeqCst) {
                    return None;
                }
                if began.elapsed() > Duration::from_secs(60) {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(1));
            };
            if named {
                symlink("../../../../bus/pci/drivers/nvme", &link).unwrap();
            }
            std::fs::read_to_string(&bind).ok()
        });
        let refused = guard.written(&moved.restored, "pci-stub").unwrap_err();
        returned.store(true, Ordering::SeqCst);
        (refused, kernel.join().unwrap())
    });
    assert_eq!(refusal(refused), unfit);
    assert_eq!(taken.as_deref(), Some(bdf), "the bind's one write");
    let shown = std::fs::read_link(&link).unwrap();
    assert_eq!(shown.file_name(), Some("nvme".as_ref()));
    assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED));
    assert!(record.is_some() && moved.record() == record);

    let moved = Bound::on("vfio-pci");
    let (record, bdf) = (moved.record(), moved.recorded.bdf());
    let (guard, link, bind) = unbound_by_its_guard(&moved);
    let refused = guard.written(&moved.restored, "pci-stub").unwrap_err();
    assert_eq!(refusal(refused), (io::ErrorKind::InvalidData, untaken));
    assert_eq!(std::fs::read_to_string(&bind).unwrap(), bdf);
    assert!(absent(&link), "the bind does not show on the link");
    assert_eq!(moved.overrides(), overrides("nvme", UNRESTORED));
    assert!(record.is_some() && moved.record() == record);

    let moved = Bound::on("vfio-pci");
    let (guard, link, bind) = unbound_by_its_guard(&moved);
    guard.written(&moved.restored, "nvme").unwrap();
    guard.written(&bind, moved.recorded.bdf()).unwrap();
    std::fs::write(&bind, "").unwrap();
    let refused = guard.written(&moved.restored, RESTORED).unwrap_err();
    assert_eq!(refusal(refused), unfit, "behind the guard's own bind");
    assert_eq!(std::fs::read_to_string(&bind).unwrap(), "");
    assert!(absent(&link));
    assert_eq!(moved.overrides(), overrides("nvme", UNRESTORED));

    let moved = Bound::on("vfio-pci");
    let (guard, link, bind) = unbound_by_its_guard(&moved);
    std::fs::write(&link, "").unwrap();
    let refused = guard.written(&moved.restored, "pci-stub").unwrap_err();
    assert_eq!(refusal(refused), unfit, "a link that cannot be read");
    assert!(absent(&bind));
    assert_eq!(moved.overrides(), overrides(UNRESTORED, UNRESTORED));

    let moved = Bound::on("vfio-pci");
    let link = moved.restored.with_file_name("driver");
    let bind = moved.host.sys().join("bus/pci/drivers/nvme/bind");
    std::fs::remove_file(&link).unwrap();
    let guard = Restoring::of(&moved.host, &moved.recorded);
    let refused = guard.written(&moved.restored, "pci-stub").unwrap_err();
    assert_eq!(refusal(refused), unfit, "unbound ahead of the guard");
    assert!(absent(&bind) && absent(&link));
    assert_eq!(moved.overrides(), overrides(UNRESTORED, UNRESTORED));
}

#[test]
fn the_release_s_writes_reach_the_recorded_address_alone_and_its_override_takes_the_record_s_values()
 {
    let bound = Bound::on("nvme");
    let bdf = bound.recorded.bdf();
    let drivers = bound.host.sys().join("bus/pci/drivers");
    let (bind, unbind) = (drivers.join("nvme/bind"), drivers.join("vfio-pci/unbind"));
    stated(&bound.host, "nvme1", THIRD_SERIAL);

    let moved = Bound::on("vfio-pci");
    through_a_release_from_vfio(&moved, RESTORED).unwrap();
    assert_eq!(moved.overrides(), overrides(RESTORED, UNRESTORED));

    let found = Restoring::of(&bound.host, &bound.recorded);
    let refused = found.written(&bound.restored, "\n").unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
    let address = "the write names another address than the record's";
    let file = "the write names another control file than the release's two";
    let elsewhere = [
        (&bound.untouched, RESTORED, address),
        (&bound.untouched, bdf, address),
        (&bind, OTHER_BDF, address),
        (&unbind, OTHER_BDF, address),
        (&drivers.join("nvme/unbind"), bdf, file),
        (&drivers.join("vfio-pci/bind"), bdf, file),
    ];
    for (path, value, why) in elsewhere {
        let refused = found.written(path, value).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{path:?}");
        assert_eq!(refused.to_string(), why, "{path:?}");
        assert!(!path.exists() || path == &bound.untouched, "{path:?}");
    }
    assert!(found.written(&bound.restored, RESTORED).is_err());
    assert_eq!(bound.overrides(), overrides(UNRESTORED, UNRESTORED));
    std::fs::create_dir_all(unbind.parent().unwrap()).unwrap();
    found.written(&unbind, bdf).unwrap();
    assert_eq!(std::fs::read_to_string(&unbind).unwrap(), bdf);
    found.written(&bind, bdf).unwrap();
    assert_eq!(std::fs::read_to_string(&bind).unwrap(), bdf);
    for value in ["nvme", "pci-stub", UNRESTORED] {
        std::fs::write(&bound.restored, UNRESTORED).unwrap();
        let refused = found.written(&bound.restored, value).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{value:?}");
        assert_eq!(
            bound.overrides(),
            overrides(RESTORED, UNRESTORED),
            "{value:?}"
        );
    }
    std::fs::write(&bound.restored, UNRESTORED).unwrap();
    found.written(&bound.restored, RESTORED).unwrap();
    assert_eq!(bound.overrides(), overrides(RESTORED, UNRESTORED));

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Link {
        Absent,
        On(&'static str),
        Unreadable,
    }
    let unfit = "the override does not fit the driver link of the recorded address";
    let driver = bound.restored.with_file_name("driver");
    let states = [
        Link::On("vfio-pci"),
        Link::On("uio_pci_generic"),
        Link::Unreadable,
        Link::Absent,
    ];
    for standing in states {
        std::fs::write(&bound.restored, UNRESTORED).unwrap();
        std::fs::remove_file(&driver).unwrap();
        match standing {
            Link::Absent => {}
            Link::On(name) => {
                std::fs::create_dir_all(drivers.join(name)).unwrap();
                symlink(format!("../../../../bus/pci/drivers/{name}"), &driver).unwrap();
            }
            Link::Unreadable => std::fs::write(&driver, "").unwrap(),
        }
        let fresh = Restoring::of(&bound.host, &bound.recorded);
        let refused = |value: &str| {
            let row = format!("{standing:?} {value:?}");
            let refused = fresh.written(&bound.restored, value).expect_err(&row);
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{standing:?}");
            assert_eq!(refused.to_string(), unfit, "{standing:?} {value:?}");
        };
        [RESTORED, "pci-stub"].into_iter().for_each(refused);
        if standing != Link::Absent {
            refused("nvme");
        }
        assert_eq!(
            bound.overrides(),
            overrides(UNRESTORED, UNRESTORED),
            "{standing:?}"
        );
        if standing == Link::Absent {
            fresh.written(&bound.restored, "nvme").unwrap();
            assert_eq!(bound.overrides(), overrides("nvme", UNRESTORED));
            fresh.written(&bind, bdf).unwrap();
            ["nvme", RESTORED].into_iter().for_each(refused);
            assert_eq!(bound.overrides(), overrides("nvme", UNRESTORED));
            symlink("../../../../bus/pci/drivers/nvme", &driver).unwrap();
        }
    }
    std::fs::remove_file(&driver).unwrap();
    symlink("../../../../bus/pci/drivers/nvme", &driver).unwrap();
    let fresh = Restoring::of(&bound.host, &bound.recorded);
    assert!(fresh.written(&bound.restored, RESTORED).is_err());
    stated(&bound.host, "nvme1", SERIAL);
    fresh.written(&bound.restored, RESTORED).unwrap();
    assert_eq!(std::fs::read_to_string(&bound.restored).unwrap(), RESTORED);
}

#[test]
fn the_kernel_read_takes_the_volume_at_the_released_record_s_address_and_namespace_alone() {
    let bound = Bound::on("nvme");
    let at = returned(&bound.host, SERIAL, &bound.recorded).unwrap();
    assert_eq!(
        (at.bdf(), at.namespace()),
        (bound.recorded.bdf(), "nvme1n1")
    );
    let elsewhere = moved(&bound.recorded, OTHER_BDF);
    assert_eq!(returned(&bound.host, SERIAL, &elsewhere), None);
    assert_eq!(returned(&bound.host, OTHER_SERIAL, &bound.recorded), None);
    assert_eq!(returned(&bound.host, THIRD_SERIAL, &bound.recorded), None);
    let size = bound.host.sys().join("class/nvme/nvme1/nvme1n1/size");
    std::fs::write(size, "8\n").unwrap();
    assert_eq!(returned(&bound.host, SERIAL, &bound.recorded), None);
    let source = include_str!("measure.rs");
    let read = concat!(
        "    let controller = returned(host, serial, whole)?;\n",
        "    node_read(host, controller.namespace(), |rdev| {\n",
        "        same_node(host.host().sys(), rdev, serial, whole)\n",
        "    })\n",
    );
    assert_eq!(source.matches(read).count(), 1);
    let opened = &source[source.find("\nfn node_read(").unwrap()..];
    let opened = &opened[..opened.find("\n}\n").unwrap()];
    let steps = [
        "    let meta = file.metadata().ok()?;\n",
        "        || !same(meta.rdev())\n    {\n        return None;\n    }\n",
        "file.read_at(",
    ];
    let at = steps.map(|step| opened.find(step));
    assert!(
        at[0].is_some() && at[0] < at[1] && at[1] < at[2],
        "{opened}"
    );
    let rdev = libc::makedev(259, 3);
    let entry = super::measure::node_entry(bound.host.sys(), rdev);
    let (nsid, sectors) = (bound.recorded.nsid(), bound.recorded.capacity() / 512);
    written(entry.join("nsid"), &format!("{nsid}\n"));
    written(entry.join("size"), &format!("{sectors}\n"));
    let function = format!("PCI_SLOT_NAME={}\n", bound.recorded.bdf());
    written(entry.join("device/device/uevent"), &function);
    let shows = |serial: &str| {
        written(entry.join("device/serial"), &format!("{serial:<20}\n"));
        super::measure::same_node(bound.host.sys(), rdev, SERIAL, &bound.recorded)
    };
    assert!(shows(SERIAL), "the opened node shows the released serial");
    assert!(!shows(OTHER_SERIAL), "the opened node shows another volume");
}

fn kinds_named(tree: &[(String, String)]) -> Vec<(String, String)> {
    use crate::oracle::guard_tests::tokens;
    let own = ["binding/kinds.rs", "binding/kinds_tests.rs"];
    let mut named = Vec::new();
    for (path, text) in tree
        .iter()
        .filter(|(path, _)| !own.contains(&path.as_str()))
    {
        let tokens = tokens(text);
        let loads = |at: usize| {
            let (before, after) = (at.checked_sub(1).map(|at| tokens[at]), tokens.get(at + 1));
            match tokens[at] {
                "kinds" => true,
                "path" => before == Some("[") && after == Some(&"="),
                "include" => after == Some(&"!"),
                _ => false,
            }
        };
        for at in (0..tokens.len()).filter(|&at| loads(at)) {
            let around = &tokens[at.saturating_sub(1)..tokens.len().min(at + 2)];
            named.push((path.clone(), around.concat()));
        }
    }
    named
}

/// `binding/kinds.rs` and `binding/kinds_tests.rs` may use `kinds` freely. Across the remaining sources, the case requires exactly one `kinds` token (`mod kinds;` in `binding.rs`) when `binding.rs` differs from `binding_start.rs`, and zero when the files match.
#[test]
fn the_binding_file_names_the_other_kinds_module_in_its_one_mod_line_alone() {
    let cell = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    assert!(tree.iter().any(|(path, _)| path == "binding_start.rs"));
    let expected = match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => Vec::new(),
        false => vec![("binding.rs".to_owned(), "modkinds;".to_owned())],
    };
    assert_eq!(kinds_named(&tree), expected);

    let source = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let planted = [
        source("commands.rs", "use super::binding::kinds::Local;"),
        source("binding.rs", "mod kinds;\nfn of() { kinds::measure(); }"),
        source("binding/kinds.rs", "pub(crate) fn measure() {}"),
        source(
            "binding/kinds_tests.rs",
            "use super::super::kinds::measure;",
        ),
        source(
            "measure.rs",
            "// kinds::measure\nconst NAME: &str = \"kinds\";",
        ),
        source("mod.rs", "#[path = \"binding/kinds.rs\"]\nmod alternate;"),
        source("exercise.rs", "include!(\"binding/kinds.rs\");"),
        source(
            "measure_tests.rs",
            "const TEXT: &str = include_str!(\"binding/kinds.rs\");",
        ),
    ];
    assert_eq!(
        kinds_named(&planted),
        [
            source("commands.rs", "::kinds::"),
            source("binding.rs", "modkinds;"),
            source("binding.rs", "{kinds::"),
            source("mod.rs", "[path="),
            source("exercise.rs", "include!"),
        ]
    );
}
