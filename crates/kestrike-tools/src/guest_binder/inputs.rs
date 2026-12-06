//! An [`Args`] can hold bounded values outside [`BOUNDS`] until [`check`](fn@super::check) refuses
//! them.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use crate::json::Integer;

/// The exact id of the ignored case the guest runs.
pub const TEST: &str = "bind::guest_tests::the_binder_binds_and_releases_the_guest_s_controller";
/// The volume whose serial the guest's NVMe controller reports.
pub const VOLUME: &str = "vol-0123456789abcdef0";
/// The instance identity the guest reads as its board's asset tag.
pub const INSTANCE: &str = "i-0123456789abcdef0";
/// The model name the guest expects its NVMe controller to report.
pub const MODEL: &str = "QEMU NVMe Ctrl";
/// The PCI vendor and device id the guest expects of its NVMe controller.
pub const PCI: &str = "1b36:0010";

/// Each bounded member of [`Args`] by name, with its lowest and highest admitted value; [`Args::bounded`]
/// gives the values in this order.
pub const BOUNDS: [(&str, u32, u32); 5] = [
    ("memory_mib", 512, 65536),
    ("cpus", 1, 64),
    ("backing_mib", 16, 65536),
    ("handshake_seconds", 1, 3600),
    ("deadline_seconds", 1, 3600),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accel {
    Kvm,
    Tcg,
}

impl Accel {
    pub fn as_str(self) -> &'static str {
        match self {
            Accel::Kvm => "kvm",
            Accel::Tcg => "tcg",
        }
    }
}

/// A run's command line as parsed. [`check`](fn@super::check) validates the bounded members against
/// [`BOUNDS`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    pub qemu: PathBuf,
    pub kernel: PathBuf,
    pub initrd: PathBuf,
    pub artifacts: PathBuf,
    pub accel: Accel,
    pub memory_mib: Integer,
    pub cpus: Integer,
    pub backing_mib: Integer,
    pub handshake_seconds: Integer,
    pub deadline_seconds: Integer,
}

impl Args {
    pub fn bounded(&self) -> [&Integer; 5] {
        [
            &self.memory_mib,
            &self.cpus,
            &self.backing_mib,
            &self.handshake_seconds,
            &self.deadline_seconds,
        ]
    }
}

/// The 29 words that start QEMU: a q35 machine with an Intel guest IOMMU, one NVMe controller over
/// `backing`, the serial console on standard input and output, and the guest's inputs on the kernel
/// command line.
pub fn guest_argv(args: &Args, backing: &Path) -> Vec<OsString> {
    let environment = [
        ("KESTRIKE_GUEST_VOLUME", VOLUME.to_owned()),
        ("KESTRIKE_GUEST_MODEL", format!("\"{MODEL}\"")),
        ("KESTRIKE_GUEST_PCI", PCI.to_owned()),
        ("KESTRIKE_GUEST_STATE_DIR", "/run/kestrike-guest".to_owned()),
        (
            "KESTRIKE_GUEST_WC_MANIFEST",
            "/etc/kestrike/wc-manifest.json".to_owned(),
        ),
        ("KESTRIKE_GUEST_TEST_ID", TEST.to_owned()),
    ];
    let mut append = "console=ttyS0 loglevel=5 intel_iommu=on iommu=nopt panic=-1".to_owned();
    for (key, value) in environment {
        append.push_str(&format!(" {key}={value}"));
    }
    let mut drive = b"file=".to_vec();
    drive.extend_from_slice(backing.as_os_str().as_bytes());
    drive.extend_from_slice(b",if=none,id=volume,format=raw");
    let word = |text: &str| OsString::from(text);
    vec![
        args.qemu.clone().into_os_string(),
        word("-machine"),
        word(&format!(
            "q35,accel={},kernel-irqchip=split",
            args.accel.as_str()
        )),
        word("-cpu"),
        // The guest's userspace needs the x86-64-v2 instructions that QEMU's default CPU model
        // lacks. `max` gives every model feature under TCG and the host's features under KVM.
        word("max"),
        word("-device"),
        word("intel-iommu,intremap=on,caching-mode=on"),
        word("-m"),
        word(&args.memory_mib.to_string()),
        word("-smp"),
        word(&args.cpus.to_string()),
        word("-nographic"),
        word("-no-reboot"),
        word("-nodefaults"),
        word("-no-user-config"),
        word("-serial"),
        word("stdio"),
        word("-smbios"),
        word(&format!("type=2,asset={INSTANCE}")),
        word("-kernel"),
        args.kernel.clone().into_os_string(),
        word("-initrd"),
        args.initrd.clone().into_os_string(),
        word("-append"),
        word(&append),
        word("-drive"),
        OsString::from_vec(drive),
        word("-device"),
        word(&format!(
            "nvme,serial={},drive=volume",
            VOLUME.replace('-', "")
        )),
    ]
}
