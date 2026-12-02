//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name the volume by its serial in each resolution and bind request.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use super::super::super::disk::{SpdkAttachError, SpdkConfig, SpdkDisk};
use super::owner::Refused;
use super::record::Binding;
use super::tools::sha256_of;
use crate::bind::{
    self, BindError, BindRequest, Controller, Mappings, MappingsError, NvmeBinding, SysfsKernel,
    VfioPosture, WcManifest, serial_of,
};
use crate::failover::evidence::Pair;
use crate::native::ArenaRegistration;
use crate::storage::ReservationLimits;

pub(crate) const KIND: &str = "ebs";
const KERNEL_DRIVER: &str = "nvme";
const MANIFEST_BYTES: u64 = 1 << 20;

#[derive(Debug)]
pub(crate) struct OwnerLock(pub(crate) bind::OwnerLock);

#[derive(Debug, Clone)]
pub(crate) struct Host(pub(crate) bind::Host);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recorded {
    nvme: NvmeBinding,
    serial: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved(Controller);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Manifest {
    wc: WcManifest,
    sha256: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Binder {
    host: Host,
    state_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unbound {
    pub(crate) why: String,
    pub(crate) unrestored: bool,
    pub(crate) manifest: bool,
}

pub(crate) fn attached(kind: &str) -> Result<(), String> {
    match kind == KIND {
        true => Ok(()),
        false => Err(format!(
            "kind {kind}: the measure command attaches {KIND} alone"
        )),
    }
}

pub(crate) fn without_eni(var: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    match var("KESTRIKE_CELL_ENI") {
        None => Ok(()),
        Some(_) => Err("KESTRIKE_CELL_ENI: the measure command binds no ENI".to_owned()),
    }
}

fn lower_hex(text: &str) -> bool {
    (text.bytes()).all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn instance_id(text: &str) -> bool {
    (text.strip_prefix("i-"))
        .is_some_and(|digits| matches!(digits.len(), 8 | 17) && lower_hex(digits))
}

pub(crate) fn boot_id(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    let widths = [8, 4, 4, 4, 12];
    groups.len() == widths.len()
        && (groups.iter().zip(widths))
            .all(|(group, width)| group.len() == width && lower_hex(group))
}

impl OwnerLock {
    pub(crate) fn acquire(state: &Path) -> io::Result<Self> {
        bind::OwnerLock::acquire(state).map(Self)
    }
}

impl Host {
    pub(crate) fn system() -> Self {
        Self(bind::Host::system())
    }

    pub(crate) fn sys(&self) -> &Path {
        &self.0.sys
    }

    pub(crate) fn dev(&self) -> &Path {
        &self.0.dev
    }

    pub(crate) fn instance_and_boot(&self) -> Option<(String, String)> {
        let (instance, boot) = self.0.shown_instance_and_boot()?;
        (instance_id(&instance) && boot_id(&boot)).then_some((instance, boot))
    }

    pub(crate) fn in_initial_pid_namespace(&self) -> io::Result<bool> {
        self.0.in_initial_pid_namespace()
    }

    pub(crate) fn on_kernel(&self, bdf: &str) -> bool {
        self.0.driver(bdf).as_deref() == Some(KERNEL_DRIVER)
    }

    pub(crate) fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        (self.0.resolve(serial))
            .map(Resolved)
            .map_err(|error| format!("{error:?}"))
    }
}

#[inline(always)]
pub(crate) fn attach<'l>(
    host: &Host,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    own: Pair,
    limits: ReservationLimits,
) -> Result<SpdkDisk<'l>, SpdkAttachError> {
    SpdkDisk::attach_qualification(&host.0, &lock.0, registration, config, own, limits)
}

fn standing(
    mappings: &Mappings,
    check: Result<(), MappingsError>,
) -> Result<(Recorded, bool), String> {
    if mappings.eni.is_some() {
        return Err("the mappings file records an ENI".to_owned());
    }
    let nvme = (mappings.nvme.as_ref()).ok_or("the mappings file records no volume")?;
    let serial = serial_of(&nvme.volume).ok_or("the mappings file records no volume ID")?;
    let recorded = Recorded {
        nvme: nvme.clone(),
        serial,
    };
    match check {
        Ok(()) => Ok((recorded, true)),
        Err(MappingsError::Boot) => Ok((recorded, false)),
        Err(error) => Err(format!("the mappings file: {error:?}")),
    }
}

pub(crate) fn held(
    lock: &OwnerLock,
    (instance, boot): (&str, &str),
) -> Result<Option<(Recorded, bool)>, String> {
    let mappings = match lock.0.mappings() {
        Ok(mappings) => mappings,
        Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(format!("the mappings file: {error:?}")),
    };
    let check = mappings.check_current(instance, boot);
    standing(&mappings, check).map(Some)
}

pub(crate) fn admitted_volume(
    lock: &OwnerLock,
    (instance, boot): (&str, &str),
    serial: &str,
    whole: Option<&Recorded>,
) -> Result<Recorded, Refused> {
    let mappings = lock.0.mappings().map_err(|_| Refused::new("mappings"))?;
    let check = mappings.check_current(instance, boot);
    match standing(&mappings, check) {
        Ok((nvme, true))
            if nvme.serial() == serial && whole.is_none_or(|expected| *expected == nvme) =>
        {
            Ok(nvme)
        }
        Ok((_, true)) => Err(Refused::new("mappings-volume")),
        _ => Err(Refused::new("mappings")),
    }
}

pub(crate) fn reusable(lock: &OwnerLock, host: &Host, manifest: &Manifest) -> Result<(), String> {
    let mappings = (lock.0.mappings()).map_err(|error| format!("the mappings file: {error:?}"))?;
    if mappings.wc != manifest.wc {
        return Err("the standing binding records another manifest".to_owned());
    }
    (host.0.check_wc(&manifest.wc)).map_err(|error| format!("{error:?}"))
}

pub(crate) fn stale_step(requested_on_kernel: bool, same_volume: bool) -> Binding {
    match requested_on_kernel && same_volume {
        true => Binding::RemoveThenBind,
        false => Binding::Refuse,
    }
}

pub(crate) fn cleared(step: Binding, state: &Path) -> Result<(), String> {
    match step {
        Binding::RemoveThenBind => Mappings::discard(&bind::mappings_path(state))
            .map_err(|error| format!("mappings: {:?}", error.kind())),
        _ => Ok(()),
    }
}

pub(crate) fn prepare_state_dir(state: &Path, owner: u32) -> io::Result<()> {
    bind::prepare_state_dir(state, owner)
}

pub(crate) fn read_bytes(
    path: &Path,
    bound: u64,
    accept: impl FnOnce(&fs::Metadata) -> bool,
) -> io::Result<Vec<u8>> {
    Mappings::read_bytes(path, bound, accept)
}

pub(crate) type Files = Mappings;

pub(crate) fn spawn_quiet() -> MutexGuard<'static, u32> {
    bind::fixture::spawn_quiet()
}

impl Manifest {
    pub(crate) fn read(path: &Path, owner: u32) -> Result<Self, String> {
        use std::os::unix::fs::MetadataExt;
        let private = |meta: &fs::Metadata| meta.uid() == owner && meta.mode() & 0o022 == 0;
        let bytes = Mappings::read_bytes(path, MANIFEST_BYTES, private)
            .map_err(|error| format!("{:?}", error.kind()))?;
        let sha256 = sha256_of(&bytes);
        let text = String::from_utf8(bytes).map_err(|_| "not UTF-8")?;
        let wc = WcManifest::parse(&text).map_err(|error| format!("{error:?}"))?;
        Ok(Self { wc, sha256 })
    }

    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }
}

fn request<'r>(serial: &'r str, wc: &'r WcManifest, allow_no_iommu: bool) -> BindRequest<'r> {
    BindRequest {
        volume: Some(serial),
        eni: None,
        posture: VfioPosture { allow_no_iommu },
        wc,
        others: &[],
    }
}

pub(crate) fn requests_a_volume_alone(serial: &str, manifest: &Manifest) -> bool {
    let request = request(serial, &manifest.wc, false);
    request.volume.is_some() && request.eni.is_none() && request.others.is_empty()
}

impl Binder {
    pub(crate) fn new(host: Host, state_dir: PathBuf) -> Self {
        Self { host, state_dir }
    }

    pub(crate) fn host(&self) -> &Host {
        &self.host
    }

    pub(crate) fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    fn product(&self) -> bind::Binder<SysfsKernel> {
        bind::Binder {
            host: self.host.0.clone(),
            kernel: SysfsKernel,
            state_dir: self.state_dir.clone(),
        }
    }

    pub(crate) fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        let request = request(serial, &manifest.wc, allow_no_iommu);
        match self.product().bind(&request) {
            Ok(mappings) => Ok(mappings
                .nvme
                .and_then(|nvme| serial_of(&nvme.volume).map(|serial| Recorded { nvme, serial }))),
            Err(error) => Err(Unbound {
                why: error.to_string(),
                unrestored: matches!(error, BindError::Unrestored(_)),
                manifest: matches!(error, BindError::Wc(_)),
            }),
        }
    }

    pub(crate) fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, String> {
        let lock = OwnerLock::acquire(&self.state_dir)
            .map_err(|error| format!("release: the owner lock: {:?}", error.kind()))?;
        let (instance, boot) =
            (self.host.instance_and_boot()).ok_or("release: the host's identity")?;
        let admitted = admitted_volume(&lock, (&instance, &boot), serial, whole)
            .map_err(|refused| format!("release: the mappings file: {}", refused.code))?;
        drop(lock);
        (self.product().release(&[])).map_err(|error| format!("release: {error}"))?;
        Ok(admitted)
    }
}

impl Recorded {
    pub(crate) fn serial(&self) -> &str {
        &self.serial
    }

    pub(crate) fn bdf(&self) -> &str {
        &self.nvme.bdf
    }

    pub(crate) fn nsid(&self) -> u32 {
        self.nvme.nsid
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.nvme.capacity
    }
}

impl Resolved {
    pub(crate) fn namespace(&self) -> &str {
        &self.0.namespace
    }

    pub(crate) fn bdf(&self) -> &str {
        &self.0.bdf
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.0.capacity
    }

    pub(crate) fn same_namespace(&self, expected: &Recorded) -> bool {
        self.0.nsid == expected.nvme.nsid
            && self.0.sector_size == expected.nvme.sector_size
            && self.0.capacity == expected.nvme.capacity
    }
}

pub(crate) use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

pub(crate) const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";
pub(crate) const INSTANCE: &str = "i-0123456789abcdef0";

pub(crate) fn output_quiet(
    command: &mut std::process::Command,
) -> io::Result<std::process::Output> {
    bind::fixture::output_quiet(command)
}

pub(crate) fn mappings_path(state: &Path) -> PathBuf {
    bind::mappings_path(state)
}

impl Host {
    pub(crate) fn rooted(root: &Path, instance: &str, boot: &str) -> Self {
        let (sys, proc) = (root.join("sys"), root.join("proc"));
        let identity = sys.join("devices/virtual/dmi/id");
        let random = proc.join("sys/kernel/random");
        fs::create_dir_all(&identity).unwrap();
        fs::create_dir_all(&random).unwrap();
        fs::create_dir_all(proc.join("self")).unwrap();
        fs::write(identity.join("board_asset_tag"), instance).unwrap();
        fs::write(random.join("boot_id"), boot).unwrap();
        fs::write(proc.join("self/mounts"), "/dev/root / xfs rw 0 0\n").unwrap();
        Self(bind::Host {
            root: root.to_owned(),
            sys,
            proc,
            ..bind::Host::system()
        })
    }

    pub(crate) fn proc(&self) -> &Path {
        &self.0.proc
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    Current,
    Boot,
    Instance,
    Version,
}

#[derive(Debug, Clone)]
pub(crate) struct Record(Mappings);

impl Record {
    pub(crate) fn sample() -> Self {
        Self(bind::mappings_tests::sample(None))
    }

    pub(crate) fn pair(&self) -> (&str, &str) {
        (&self.0.instance, &self.0.boot)
    }

    pub(crate) fn write(&self, state: &Path) {
        self.0.write(&bind::mappings_path(state)).unwrap();
    }

    pub(crate) fn manifest(&self) -> Manifest {
        Manifest {
            wc: self.0.wc.clone(),
            sha256: sha256_of(b""),
        }
    }

    pub(crate) fn standing(&self, check: Check) -> Result<(Recorded, bool), String> {
        let check = match check {
            Check::Current => Ok(()),
            Check::Boot => Err(MappingsError::Boot),
            Check::Instance => Err(MappingsError::Instance),
            Check::Version => Err(MappingsError::Version),
        };
        standing(&self.0, check)
    }

    pub(crate) fn approved_on(&self, host: &Host) -> Self {
        let mut other = self.0.clone();
        let written = |path: PathBuf, bytes: &[u8]| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        };
        let config = b"CONFIG_VFIO=y\nCONFIG_VFIO_NOIOMMU=y\n# CONFIG_IOMMUFD is not set\nCONFIG_VFIO_PCI=m\n";
        let kernel = other.wc.kernel.clone();
        written(
            host.0.proc.join("sys/kernel/osrelease"),
            format!("{kernel}\n").as_bytes(),
        );
        written(
            host.0
                .under_root(Path::new(&format!("/boot/config-{kernel}"))),
            config,
        );
        other.wc.config_sha256 = sha256_of(config);
        fs::create_dir_all(host.0.sys.join("class/iommu")).unwrap();
        for module in &mut other.wc.modules {
            let image = format!("\x7fELF\0srcversion={}\0", module.srcversion);
            written(host.0.under_root(&module.file), image.as_bytes());
            module.sha256 = sha256_of(image.as_bytes());
            let loaded = host.0.sys.join("module").join(&module.name);
            written(loaded.join("initstate"), b"live\n");
            written(
                loaded.join("srcversion"),
                format!("{}\n", module.srcversion).as_bytes(),
            );
        }
        Self(other)
    }

    pub(crate) fn with_eni(&self) -> Self {
        let mut other = self.0.clone();
        other.eni = Some(bind::mappings_tests::eni(1));
        Self(other)
    }

    pub(crate) fn without_volume(&self) -> Self {
        let mut other = self.0.clone();
        other.nvme = None;
        Self(other)
    }

    pub(crate) fn of_another_manifest(&self) -> Self {
        let mut other = self.0.clone();
        other.wc.kernel.push_str("-other");
        Self(other)
    }

    pub(crate) fn swapped(&self, serial: &str, bdf: &str) -> Self {
        let mut other = self.0.clone();
        if let Some(nvme) = other.nvme.as_mut() {
            nvme.volume = serial.replacen("vol", "vol-", 1);
            nvme.bdf = bdf.to_owned();
        }
        Self(other)
    }

    pub(crate) fn of_another_kind(&self) -> Option<Self> {
        None
    }

    pub(crate) fn write_in_the_other_format(&self, state: &Path) {
        let path = bind::mappings_path(state);
        self.0.write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let (version, fields) = text.split_once('\n').unwrap();
        assert!(version.ends_with("=3"), "{version}");
        let version = version.replace("=3", "=4");
        let serial = (self.0.nvme.as_ref()).and_then(|nvme| serial_of(&nvme.volume));
        let added = format!(
            "nvme.kind=ebs\nnvme.serial={}\nnvme.pci=1d0f:8061\n",
            serial.unwrap()
        );
        let at = fields.find("eni.").unwrap_or(fields.len());
        let (nvme, eni) = fields.split_at(at);
        fs::write(&path, format!("{version}\n{nvme}{added}{eni}")).unwrap();
    }
}

pub(crate) fn moved(recorded: &Recorded, bdf: &str) -> Recorded {
    let mut moved = recorded.clone();
    moved.nvme.bdf = bdf.to_owned();
    moved
}

pub(crate) fn controller_of(recorded: &Recorded, (nsid, capacity): (u32, u64)) -> Resolved {
    let held = &recorded.nvme;
    Resolved(Controller {
        bdf: held.bdf.clone(),
        namespace: "nvme1n1".to_owned(),
        nsid,
        sector_size: held.sector_size,
        capacity,
    })
}

pub(crate) enum Reach {}

pub(crate) enum Records {}

pub(crate) struct Tenancy {
    pub(crate) authority: crate::storage::ServingAuthority,
    pub(crate) records: Option<Records>,
}

pub(crate) struct Draw(Tenancy);

impl Draw {
    pub(crate) fn take(self, _lock: &bind::OwnerLock) -> Result<Tenancy, String> {
        Ok(self.0)
    }
}

pub(crate) fn draw(lock: &mut bind::OwnerLock, _own: Pair) -> Draw {
    Draw(Tenancy {
        authority: crate::soak::tenure_authority(lock),
        records: None,
    })
}

pub(crate) fn read_step<P: crate::storage::Platform, D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, P, D>,
    records: &mut Records,
) -> Result<(), crate::soak::SoakFailure> {
    match *records {}
}

pub(crate) fn format<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
    _records: Option<&mut Records>,
) -> Result<(), crate::soak::SoakFailure> {
    volume
        .format()
        .map_err(|outcome| crate::soak::SoakFailure::Metadata { outcome })
}

pub(crate) fn begin_replay<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
    _records: Option<&mut Records>,
) -> Result<Option<bool>, crate::soak::SoakFailure> {
    if volume.readiness() != crate::storage::Readiness::Loaded {
        return Ok(Some(false));
    }
    let feed = volume.storage().feed;
    Ok(Some(volume.begin_replay(feed, 0).is_ok()))
}

pub(crate) fn window_open<P: crate::storage::Platform, D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, P, D>,
) -> bool {
    true
}

pub(crate) fn staged_checksum<P: crate::storage::Platform>(
    _storage: &crate::storage::Storage<P>,
) -> Option<crate::storage::Crc32c> {
    Some(crate::storage::Crc32c::detect())
}

macro_rules! head_form {
    ($($tokens:tt)*) => {};
}
pub(crate) use head_form;

macro_rules! forward_single_reach {
    () => {};
}
pub(crate) use forward_single_reach;
