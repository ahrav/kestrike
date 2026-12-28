use std::fs;
use std::path::{Path, PathBuf};

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{LATER_BOOT, new_binder, observed, rebooted, request};
use super::fixture::{BDF, FakeKernel, FakeMetadata, Fixture};
use super::identity::IdentityError;

#[derive(Clone, Copy)]
enum Take {
    Gone(&'static [&'static str]),
    Text(&'static str, &'static str),
}

fn rows() -> Vec<(&'static str, Take)> {
    const PARAMETER: &str = "sys/module/vfio/parameters/enable_unsafe_noiommu_mode";
    vec![
        (
            "VFIO not loaded",
            Take::Gone(&[
                "sys/module/vfio_pci",
                "sys/module/vfio",
                "sys/bus/pci/drivers/vfio-pci",
            ]),
        ),
        (
            "the vfio-pci driver not registered",
            Take::Gone(&["sys/bus/pci/drivers/vfio-pci"]),
        ),
        ("VFIO's no-IOMMU mode off", Take::Text(PARAMETER, "N\n")),
        (
            "no parameter for VFIO's no-IOMMU mode",
            Take::Gone(&[PARAMETER]),
        ),
        (
            "an IOMMU beside VFIO's no-IOMMU mode",
            Take::Text("sys/class/iommu/smmu3.0", ""),
        ),
        (
            "another kernel",
            Take::Text("proc/sys/kernel/osrelease", "6.12.115-wc\n"),
        ),
        (
            "no configuration file of the kernel",
            Take::Gone(&["boot/config-6.1.0-wc"]),
        ),
        (
            "another configuration of the kernel",
            Take::Text("boot/config-6.1.0-wc", "CONFIG_VFIO=y\n"),
        ),
        (
            "no module file",
            Take::Gone(&["lib/modules/6.1.0-wc/extra/vfio-pci.ko"]),
        ),
        (
            "another vfio-pci loaded",
            Take::Text(
                "sys/module/vfio_pci/srcversion",
                "0123456789ABCDEF0123456\n",
            ),
        ),
        (
            "the instance's tag gone",
            Take::Gone(&["sys/devices/virtual/dmi/id/board_asset_tag"]),
        ),
        (
            "another instance's tag",
            Take::Text(
                "sys/devices/virtual/dmi/id/board_asset_tag",
                "i-0fffffffffffffff0\n",
            ),
        ),
        (
            "the boot ID gone",
            Take::Gone(&["proc/sys/kernel/random/boot_id"]),
        ),
        ("the mount table gone", Take::Gone(&["proc/self/mountinfo"])),
        (
            "the controller not enumerated",
            Take::Gone(&["sys/class/nvme/nvme1"]),
        ),
        (
            "no directory for the device locks",
            Take::Gone(&["run/kestrike-bind"]),
        ),
    ]
}

fn aside(root: &Path, path: &Path) -> PathBuf {
    let name = path.strip_prefix(root).unwrap().to_str().unwrap();
    root.join("aside").join(name.replace('/', "_"))
}

/// Parts of the host that a row changed: each path with the entry that stood there, if one did.
type Stood = Vec<(PathBuf, bool)>;

fn take(fixture: &Fixture, taken: Take) -> Stood {
    let root = &fixture.host.root;
    fs::create_dir_all(root.join("aside")).unwrap();
    let away = |path: PathBuf| {
        let stood = fs::symlink_metadata(&path).is_ok();
        if stood {
            fs::rename(&path, aside(root, &path)).unwrap();
        }
        (path, stood)
    };

    match taken {
        Take::Gone(entries) => entries.iter().map(|entry| away(root.join(entry))).collect(),
        Take::Text(entry, text) => {
            let stood = away(root.join(entry));
            fs::write(&stood.0, text).unwrap();
            vec![stood]
        }
    }
}

fn put_back(fixture: &Fixture, stood: Stood) {
    let root = &fixture.host.root;
    for (path, stood) in stood {
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir_all(&path);
        if stood {
            fs::rename(aside(root, &path), &path).unwrap();
        }
    }
    for left in ["sys/class/nvme/nvme7", "sys/bus/pci/devices/0000:00:1e.0"] {
        let _ = fs::remove_dir_all(root.join(left));
    }
}

/// The status `kestrike-bind --earlier-boot` ends with, by the arms of its `exit_status`.
fn status(ended: &Result<String, BindError>) -> u8 {
    match ended {
        Ok(_) => 0,
        Err(BindError::Lock(held)) if held.kind() == std::io::ErrorKind::WouldBlock => 75,
        Err(BindError::Identity(
            IdentityError::NotFound
            | IdentityError::Namespaces(0)
            | IdentityError::Unverifiable("rings-listing" | "processes-listing"),
        )) => 75,
        Err(_) => 1,
    }
}

fn bind(fixture: &Fixture, binder: &Binder<FakeKernel>, wc: &super::wc::WcManifest) -> String {
    let metadata = FakeMetadata::new();
    let writes = binder.kernel.writes.borrow().len();
    let asked = request(true, false, &metadata, wc, &[]);
    let ended = binder.bind_earlier(&asked).0;
    let ended = ended.map(|(boot, _)| format!("bound over boot {boot}"));
    let status = status(&ended);
    let ended = ended.unwrap_or_else(|error| format!("REFUSED {error}"));
    let record = fs::read_to_string(mappings_path(&binder.state_dir)).unwrap();
    let stated = |key: &str| {
        let line = record.lines().find_map(|line| line.strip_prefix(key));
        line.unwrap_or("none").to_owned()
    };
    format!(
        "exit {status} {} [record boot={} bdf={}; {} driver writes; {BDF} on {:?}]",
        ended.replace('\n', " // "),
        stated("boot="),
        stated("nvme.bdf="),
        binder.kernel.writes.borrow().len() - writes,
        observed(fixture, BDF).0,
    )
}

#[test]
fn morning_bind_rows() {
    for (what, taken) in rows() {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&binder.host);
        rebooted(&fixture, &binder, (true, false));
        let stood = take(&fixture, taken);
        let gone = bind(&fixture, &binder, &manifest);

        put_back(&fixture, stood);
        let back = bind(&fixture, &binder, &manifest);
        assert!(LATER_BOOT.len() == 36, "premise: a boot ID");
        crate::native::morning_env_tests::morning_row(&format!(
            "ROW|bind|{what}|{gone}|back: {back}"
        ));
    }
}

/// Writes the records of a volume and of a network interface, stamped with the running host's instance and boot,
/// into the two directories below the one that `MORNING_STATE` names. Neither recorded address holds a function.
#[test]
fn morning_records_of_the_running_host() {
    let Some(base) = std::env::var_os("MORNING_STATE").map(PathBuf::from) else {
        return;
    };
    let shown = super::Host::system().shown_instance_and_boot();
    let (instance, boot) = shown.expect("the running host's instance and boot");
    let of = |nvme: bool| {
        let mut record = super::mappings_tests::sample(Some("unused"));
        (record.instance, record.boot) = (instance.clone(), boot.clone());
        if nvme {
            record.nvme.as_mut().unwrap().bdf = "0000:7f:1f.0".into();
            record.eni = None;
        } else {
            let mut bound = super::mappings_tests::eni(1);
            bound.eni.bdf = "0000:7f:1e.0".into();
            record.eni = Some(bound);
            record.nvme = None;
        }
        record
    };
    of(true).write(&base.join("volume/mappings")).unwrap();
    of(false).write(&base.join("client/mappings")).unwrap();
}

/// What each command of the binder says over the record of a host that an image was made from, and over the record
/// of a volume that left the host while it was down.
#[test]
fn morning_bind_records_no_command_clears() {
    let tag = "sys/devices/virtual/dmi/id/board_asset_tag";
    for (what, taken) in [
        (
            "another instance's record",
            Take::Text(tag, "i-0fffffffffffffff0\n"),
        ),
        (
            "the record of a volume that left the host",
            Take::Gone(&["sys/class/nvme/nvme1", "sys/bus/pci/devices/0000:00:1f.0"]),
        ),
    ] {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&binder.host);
        let metadata = FakeMetadata::new();
        rebooted(&fixture, &binder, (true, false));
        let _stood = take(&fixture, taken);
        let earlier = bind(&fixture, &binder, &manifest);
        let asked = request(true, false, &metadata, &manifest, &[]);
        let by_hand = binder
            .bind(&asked)
            .map(drop)
            .map_err(|error| error.to_string());
        let released = binder.release(&[]).map_err(|error| error.to_string());
        let stands = mappings_path(&binder.state_dir).exists();
        crate::native::morning_env_tests::morning_row(&format!(
            "ROW|bind|{what}|bind --earlier-boot: {earlier}|bind: {by_hand:?}|release: {released:?}|record stands: {stands}"
        ));
    }
}
