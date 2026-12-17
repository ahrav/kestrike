//! `kestrike-bind` binds the configured volume's NVMe controller, the
//! dataplane ENI, or both to `vfio-pci` for Kestrike, or releases them back
//! to their kernel drivers. `crates/kestrike/help/kestrike-bind.md` lists
//! usage and requirements for binding and release.
//!
//! Argument parsing precedes the privilege check.
//!
#![doc = include_str!("../../help/kestrike-bind.md")]

use std::ffi::OsString;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kestrike::bind::{
    BindError, BindRequest, Binder, DeviceKind, DeviceRequest, EniError, EniRequest, Host,
    IdentityError, Imds, KernelMismatch, MappingsError, ModuleLine, PathFault, StateDirFault,
    StateDirRefusal, SysfsKernel, VfioPosture, WcError, WcManifest, is_cache_volume, is_eni_id,
    is_serial, is_volume_id, prepare_state_dir,
};
use kestrike::net::MAX_PEERS;

/// Seconds the metadata session token stays valid: past the slowest bind, whose next-hop solicitations run five rounds of one second.
const TOKEN_TTL: u32 = 3600;

/// The usage and requirements `--help` prints.
const HELP: &str = include_str!("../../help/kestrike-bind.md");

/// A closed output pipe can cause either the write or the flush to fail.
fn help() -> ExitCode {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    match out.write_all(HELP.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrike-bind: the help text: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What a validated request does.
enum Action {
    Release,
    /// A bind under the write-combining manifest at this path.
    Bind(PathBuf),
}

/// A request whose every argument matches its grammar and whose arguments
/// together choose one action.
struct Arguments {
    action: Action,
    volume: Option<String>,
    kind: Option<DeviceKind>,
    serial: Option<String>,
    eni: Option<String>,
    peers: Vec<Ipv4Addr>,
    allow_no_iommu: bool,
    state_dir: PathBuf,
    others: Vec<PathBuf>,
}

impl Arguments {
    fn device(&self) -> Option<DeviceRequest<'_>> {
        (self.volume.as_deref())
            .map(|volume| DeviceRequest::stated(self.kind, volume, self.serial.as_deref()))
    }
}

fn usage(message: &str) -> ExitCode {
    eprintln!(
        "kestrike-bind: {message}; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu]; or --release; and optionally --state-dir <dir> and --other-state-dir <dir>..."
    );
    ExitCode::from(2)
}

#[derive(Debug, PartialEq, Eq)]
struct Slip {
    cause: String,
    remedy: String,
}

impl Slip {
    fn of(cause: impl Into<String>, remedy: impl Into<String>) -> Option<Self> {
        Some(Self {
            cause: cause.into(),
            remedy: remedy.into(),
        })
    }

    fn lines(&self) -> [String; 2] {
        [
            format!("kestrike-bind: cause: {}", self.cause),
            format!("kestrike-bind: remedy: {}", self.remedy),
        ]
    }
}

fn explain(slip: Option<Slip>) {
    for line in slip.iter().flat_map(Slip::lines) {
        eprintln!("{line}");
    }
}

#[derive(Default)]
struct Given {
    release: bool,
    volume: bool,
    eni: bool,
    peers: bool,
    manifest: bool,
    allow_no_iommu: bool,
    kind: bool,
    serial: bool,
}

/// `choose_one` pairs each applicable cause with a remedy in the same order.
fn choose_one(given: &Given) -> Slip {
    let mut causes = Vec::new();
    let mut remedies = Vec::new();
    if given.release {
        let bind = [
            (given.volume, "--volume"),
            (given.eni, "--eni"),
            (given.peers, "--peer"),
            (given.manifest, "--wc-manifest"),
            (given.allow_no_iommu, "--allow-no-iommu"),
            (given.kind, "--kind"),
            (given.serial, "--serial"),
        ];
        let named: Vec<&str> = (bind.iter())
            .filter(|(on, _)| *on)
            .map(|(_, name)| *name)
            .collect();
        let named = named.join(", ");
        causes.push(format!("--release came with {named}, an option of a bind"));
        remedies.push(format!(
            "drop {named} from the release, or drop --release to bind"
        ));
    } else {
        if !given.volume && !given.eni {
            causes.push("the command gives none of --release, --volume and --eni".to_owned());
            remedies.push(
                "give --release, or --wc-manifest <file> with --volume <id>, --eni <id> --peer <ipv4>..., or both"
                    .to_owned(),
            );
        }
        if given.eni && !given.peers {
            causes.push("--eni came with no --peer".to_owned());
            remedies.push("give --peer <ipv4> for each peer the ENI reaches".to_owned());
        }
        if given.peers && !given.eni {
            causes.push("--peer came with no --eni".to_owned());
            remedies.push("give the --eni that reaches the peers, or drop --peer".to_owned());
        }
    }
    Slip {
        cause: causes.join("; "),
        remedy: remedies.join("; "),
    }
}

fn state_dir_slip(state_dir: &Path, error: &io::Error) -> Option<Slip> {
    let refusal = StateDirRefusal::of(error)?;
    let (path, dir) = (refusal.path().display(), state_dir.display());
    let on_the_way = match refusal.path() == state_dir {
        true => format!("the state directory {dir}"),
        false => format!("{path}, on the way to the state directory {dir},"),
    };
    match refusal.fault() {
        StateDirFault::Untrusted(PathFault::Owner(uid)) => Slip::of(
            format!("{on_the_way} is owned by user {uid}, and that path admits root alone"),
            format!("give {path} to root, as chown root {path} does, or name another --state-dir"),
        ),
        StateDirFault::Untrusted(PathFault::Writable(mode)) => Slip::of(
            format!(
                "{on_the_way} grants its group or other users write permission (mode {mode:04o})"
            ),
            format!(
                "remove those write bits, as chmod go-w {path} does, or name another --state-dir"
            ),
        ),
        StateDirFault::Untrusted(PathFault::Remote) => Slip::of(
            format!("{on_the_way} stands on a remote file system type"),
            "name a --state-dir on a local file system, such as one under /run",
        ),
        StateDirFault::Untrusted(PathFault::Unread) => Slip::of(
            format!("{on_the_way} could not be opened, or its file system type or metadata read"),
            "name a --state-dir whose every directory root owns and alone can write",
        ),
        StateDirFault::Untrusted(PathFault::Unresolved) => Slip::of(
            format!(
                "the path of the state directory {dir} does not resolve at {path}: its canonical \
                 form, the current directory or a link's target could not be read, or it passes \
                 more links than the kernel follows"
            ),
            "name the --state-dir by an absolute path whose links all resolve",
        ),
        StateDirFault::Create(made) if made.kind() == io::ErrorKind::AlreadyExists => Slip::of(
            format!("{on_the_way} exists and is no directory"),
            "name a --state-dir that is a directory or stands absent",
        ),
        StateDirFault::Create(made) if made.kind() == io::ErrorKind::NotADirectory => Slip::of(
            format!(
                "an entry above {path}, on the way to the state directory {dir}, is no directory"
            ),
            "name a --state-dir whose every entry above it is a directory",
        ),
        StateDirFault::Untrusted(PathFault::Proc) | StateDirFault::Create(_) => None,
    }
}

const LINES: &str = "write the manifest's lines as kestrike-bind --help lists them";

fn manifest_slip(path: &Path, error: &WcError) -> Option<Slip> {
    let file = path.display();
    let named = "give --wc-manifest the path of the manifest's own regular file";
    match error {
        WcError::ManifestFile { kind, .. } if *kind == io::ErrorKind::NotFound => {
            Slip::of(format!("no file stands at {file}"), named)
        }
        WcError::ManifestFile { step, kind }
            if *step == "open" && *kind == io::Error::from_raw_os_error(libc::ELOOP).kind() =>
        {
            Slip::of(
                format!("{file} is a symbolic link, which the open with O_NOFOLLOW refuses"),
                named,
            )
        }
        WcError::ManifestFile { kind, .. } if *kind == io::ErrorKind::IsADirectory => {
            Slip::of(format!("{file} is a directory"), named)
        }
        WcError::ManifestFile { kind, .. } if *kind == io::ErrorKind::NotADirectory => {
            Slip::of(format!("an entry above {file} is no directory"), named)
        }
        WcError::ManifestFile { step, kind } if *kind == io::ErrorKind::PermissionDenied => {
            Slip::of(format!("the {step} of {file} was denied permission"), named)
        }
        WcError::ManifestFile { step, kind }
            if *step == "read" && *kind == io::ErrorKind::InvalidData =>
        {
            Slip::of(format!("{file} holds bytes outside UTF-8"), LINES)
        }
        WcError::Manifest("mode") => Slip::of(
            format!("{file} grants its group or other users write permission"),
            format!("remove those write bits, as chmod go-w {file} does"),
        ),
        WcError::Manifest("owner") => Slip::of(
            format!("{file} is owned by another user than root"),
            format!("give the file to root, as chown root {file} does"),
        ),
        WcError::Manifest("line") => Slip::of(
            format!("a line of {file} that is not whitespace alone holds no ="),
            LINES,
        ),
        WcError::Manifest("key") => Slip::of(
            format!(
                "a line of {file} holds a key other than the four the manifest takes: kernel, \
                 config_sha256, patch and module"
            ),
            LINES,
        ),
        WcError::Manifest(key @ ("kernel" | "config_sha256" | "patch")) => Slip::of(
            format!("the {key}= line of {file} is absent, stands twice, is empty or holds a ="),
            format!(
                "write one {key}= line whose value holds no =, as kestrike-bind --help lists it"
            ),
        ),
        WcError::ManifestModule(ModuleLine::Form) => Slip::of(
            format!(
                "a module= line of {file} is not <name>:<file>:<sha256>:<srcversion> with a name \
                 of ASCII letters, digits and _, an absolute file, and a digest and a srcversion \
                 that are not empty"
            ),
            "write each module= line in that form",
        ),
        WcError::ManifestModule(ModuleLine::Equals) => Slip::of(
            format!("a module= line of {file} holds a = in its value"),
            "take the = out of the line's file, digest or srcversion",
        ),
        WcError::ManifestModule(ModuleLine::Repeated(name)) => Slip::of(
            format!("the module {name} stands on two module= lines of {file}"),
            format!("keep one module={name}: line, the approved module's"),
        ),
        _ => None,
    }
}

fn module_file_slip(path: &Path, read: &io::Result<std::fs::Metadata>) -> Option<Slip> {
    let file = path.display();
    let named =
        "name in its module= line the approved module's uncompressed file by its absolute path";
    match read {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Slip::of(format!("the module file {file} is absent"), named)
        }
        Err(error) => Slip::of(
            format!("the module file {file} could not be read: {error}"),
            named,
        ),
        Ok(meta) => {
            let mut causes = Vec::new();
            let mut remedies = Vec::new();
            if meta.uid() != 0 {
                causes.push(format!("user {} owns it", meta.uid()));
                remedies.push(format!("give it to root, as chown root {file} does"));
            }
            if meta.mode() & 0o022 != 0 {
                let mode = meta.mode() & 0o7777;
                causes.push(format!(
                    "its group or other users can write it (mode {mode:04o})"
                ));
                remedies.push(format!(
                    "remove those write bits, as chmod go-w {file} does"
                ));
            }
            (!causes.is_empty()).then(|| Slip {
                cause: format!("the module file {file}: {}", causes.join(", and ")),
                remedy: remedies.join("; "),
            })
        }
    }
}

impl Arguments {
    fn manifest(&self) -> Option<&Path> {
        match &self.action {
            Action::Bind(path) => Some(path),
            Action::Release => None,
        }
    }

    fn others_given(&self) -> String {
        (self.others.iter())
            .map(|other| format!(" --other-state-dir {}", other.display()))
            .collect()
    }

    fn others_named(&self) -> String {
        let named: Vec<String> = (self.others.iter())
            .map(|o| o.display().to_string())
            .collect();
        named.join(", ")
    }

    fn looked_up(&self) -> String {
        match (&self.serial, &self.volume) {
            (Some(serial), _) => format!("the --serial {serial}"),
            (None, Some(volume)) => {
                let serial = volume.replacen("vol-", "vol", 1);
                format!("{serial}, the --volume {volume} in its vol form")
            }
            (None, None) => "the --volume".to_owned(),
        }
    }
}

fn identity_slip(error: &IdentityError, arguments: &Arguments) -> Option<Slip> {
    let looked_up = arguments.looked_up();
    let kinds = "ebs or hdd for the model \"Amazon Elastic Block Store\", nvme or hdd for \
                 \"Amazon EC2 NVMe Instance Storage\"";
    match error {
        IdentityError::NotFound => Slip::of(
            format!("no NVMe controller of this host carries the serial {looked_up}"),
            "give the --volume, and for an instance storage disk the --serial, of a volume \
             attached to this instance",
        ),
        IdentityError::Duplicate => Slip::of(
            format!("more than one NVMe controller carries the serial {looked_up}"),
            "give the --kind and --serial that one controller alone reports",
        ),
        IdentityError::KindModel {
            kind,
            read: Some(model),
        } => Slip::of(
            format!("the controller's model {model:?} is no model of --kind {kind}"),
            format!("give the --kind its model states, {kinds}, or the --volume meant"),
        ),
        IdentityError::KindPci {
            kind,
            read: Some((vendor, device)),
        } => Slip::of(
            format!(
                "the controller's PCI pair {vendor:04x}:{device:04x} is no pair of --kind {kind}"
            ),
            format!("give the --kind of that controller, {kinds}, or the --volume meant"),
        ),
        IdentityError::SerialStated { kind } => Slip::of(
            format!(
                "the command gives --serial, and under --kind {kind} the controller's serial is its volume ID"
            ),
            "drop --serial, or give the --kind of the instance storage disk meant, nvme or hdd",
        ),
        IdentityError::SerialMissing { kind } => Slip::of(
            format!(
                "under --kind {kind} the controller's serial comes from --serial, and the command gives none"
            ),
            "give --serial with the serial the controller reports",
        ),
        _ => None,
    }
}

fn eni_slip(error: &EniError, arguments: &Arguments) -> Option<Slip> {
    let eni = arguments.eni.as_deref().unwrap_or_default();
    match error {
        EniError::NotFound => Slip::of(
            format!(
                "the instance metadata lists no interface {eni}, or no network device of this host \
                 carries its MAC"
            ),
            "give the --eni of an interface attached to this instance",
        ),
        EniError::Primary => Slip::of(
            format!("--eni {eni} is the instance's primary interface, device 0 of network card 0"),
            "give the --eni of the dataplane interface, a secondary one",
        ),
        EniError::NextHop(hop) => {
            let peers: Vec<String> = arguments.peers.iter().map(Ipv4Addr::to_string).collect();
            Slip::of(
                format!(
                    "the next hop {hop} toward the --peer addresses {} stayed unresolved after \
                     five rounds of solicitation",
                    peers.join(", ")
                ),
                "give --peer addresses the ENI's subnet reaches, each peer, or the gateway toward \
                 it, up",
            )
        }
        _ => None,
    }
}

fn bind_slip(
    error: &BindError,
    arguments: &Arguments,
    manifest: Option<&WcManifest>,
) -> Option<Slip> {
    let dir = arguments.state_dir.display();
    let release = arguments.manifest().is_none();
    let others = arguments.others_named();
    match error {
        BindError::AlreadyBound => Slip::of(
            format!(
                "an entry other than a symbolic link stands at {dir}/mappings, where a bind \
                 records its devices; the bind reads neither its contents nor its boot"
            ),
            format!(
                "where it records a binding of this boot, release it with kestrike-bind \
                 --release --state-dir {dir}{}; where this bind belongs to another directory, \
                 give that one as --state-dir; where that release refuses it as Mappings(Boot), \
                 a record of an earlier boot, escalate with this output to the owner of the \
                 host's bindings, and leave the file in place",
                arguments.others_given()
            ),
        ),
        BindError::Request if arguments.peers.len() > MAX_PEERS => Slip::of(
            format!(
                "the command gives {} --peer addresses, more than {MAX_PEERS}",
                arguments.peers.len()
            ),
            format!("give at most {MAX_PEERS} --peer addresses"),
        ),
        BindError::Mappings(MappingsError::Io(read)) if read.kind() == io::ErrorKind::NotFound => {
            match (release, others.is_empty()) {
                (true, true) => Slip::of(
                    format!("the state directory {dir} holds no record named mappings"),
                    "give --state-dir the directory the bind was made with",
                ),
                (true, false) => Slip::of(
                    format!(
                        "the state directory {dir} holds no record named mappings, or an \
                         --other-state-dir names no directory: {others}"
                    ),
                    "give --state-dir the directory the bind was made with, and each \
                     --other-state-dir another owner's state directory",
                ),
                (false, false) => Slip::of(
                    format!("an --other-state-dir names no directory: {others}"),
                    "give each --other-state-dir another owner's state directory",
                ),
                (false, true) => None,
            }
        }
        BindError::Mappings(MappingsError::Format("state directory")) if !others.is_empty() => {
            Slip::of(
                format!(
                    "an --other-state-dir names an entry that is no directory, or one replaced \
                     during the check: {others}"
                ),
                "give each --other-state-dir another owner's state directory",
            )
        }
        BindError::Wc(WcError::Kernel(mismatch)) => kernel_slip(mismatch, arguments),
        BindError::Wc(WcError::Loaded(name)) => loaded_slip(name, arguments, manifest),
        BindError::Wc(WcError::Module(name)) => module_slip(name, arguments, manifest),
        BindError::Posture => posture_slip(arguments),
        BindError::Identity(error) => identity_slip(error, arguments),
        BindError::Eni(error) => eni_slip(error, arguments),
        _ => None,
    }
}

fn module_slip(name: &str, arguments: &Arguments, manifest: Option<&WcManifest>) -> Option<Slip> {
    let path = arguments.manifest()?.display();
    let line = manifest.and_then(|manifest| manifest.modules.iter().find(|m| m.name == name))?;
    let file = line.file.display();
    Slip::of(
        format!(
            "the file {file} of the module={name}: line of {path} could not be read, its SHA-256 \
             is not {}, or its first srcversion= entry is absent or not {}",
            line.sha256, line.srcversion
        ),
        format!(
            "correct the module={name}: line of {path}: the approved file, its SHA-256 as \
             sha256sum {file} prints it, and its srcversion as modinfo -F srcversion {file} prints it"
        ),
    )
}

fn posture_slip(arguments: &Arguments) -> Option<Slip> {
    let carried = match arguments.allow_no_iommu {
        true => "carries",
        false => "carries no",
    };
    Slip::of(
        format!(
            "one of these holds: the IOMMU class /sys/class/iommu, the mount table or \
             /sys/module/vfio/parameters/enable_unsafe_noiommu_mode could not be read; the host \
             has no guest IOMMU, and that parameter is not Y or the command gives no \
             --allow-no-iommu; the host has a guest IOMMU and the parameter reads Y; the vfio-pci \
             driver is not loaded. The command {carried} --allow-no-iommu"
        ),
        "load vfio-pci; on a host with no guest IOMMU, set the parameter to Y and give \
         --allow-no-iommu where the host stands on the no-IOMMU allowlist; on a host with a guest \
         IOMMU, set the parameter to N",
    )
}

fn kernel_slip(mismatch: &KernelMismatch, arguments: &Arguments) -> Option<Slip> {
    let dir = arguments.state_dir.display();
    let (whose, binding) = match arguments.manifest() {
        Some(path) => (format!("the manifest {}", path.display()), false),
        None => (
            format!("the manifest the record {dir}/mappings holds"),
            true,
        ),
    };
    let again = "and run the command again";
    match mismatch {
        KernelMismatch::ReleaseUnread { approved } => Slip::of(
            format!(
                "the running kernel's release in /proc/sys/kernel/osrelease could not be read, a \
                 mount covers it, or the mount table could not be read, so it is not compared \
                 with kernel={approved} of {whose}"
            ),
            format!(
                "run kestrike-bind in the host's own mount namespace, with the host's /proc, {again}"
            ),
        ),
        KernelMismatch::Release { running, approved } => Slip::of(
            format!(
                "the running kernel's release {running} differs from kernel={approved} of {whose}"
            ),
            match binding {
                true => format!("boot the kernel {approved} the binding was made under, {again}"),
                false => format!(
                    "give --wc-manifest a manifest approved for {running}, or boot the kernel {approved}"
                ),
            },
        ),
        KernelMismatch::ConfigUnread { release, approved } => Slip::of(
            format!(
                "/boot/config-{release} could not be read, so its SHA-256 is not compared with \
                 config_sha256={approved} of {whose}"
            ),
            format!("install the configuration of {release} as /boot/config-{release}, {again}"),
        ),
        KernelMismatch::Digest {
            release,
            computed,
            approved,
        } => Slip::of(
            format!(
                "the SHA-256 of /boot/config-{release} is {computed}, and config_sha256 of {whose} \
                 is {approved}"
            ),
            match binding {
                true => format!(
                    "install the configuration of {release} the binding was made under as \
                     /boot/config-{release}, {again}"
                ),
                false => format!(
                    "give --wc-manifest a manifest approved for this configuration, or install the \
                     approved configuration as /boot/config-{release}"
                ),
            },
        ),
    }
}

fn loaded_slip(name: &str, arguments: &Arguments, manifest: Option<&WcManifest>) -> Option<Slip> {
    let dir = arguments.state_dir.display();
    let lined = |manifest: &WcManifest| manifest.modules.iter().any(|m| m.name == name);
    if let (Some(path), Some(manifest)) = (arguments.manifest(), manifest)
        && name == "vfio_pci"
        && !lined(manifest)
    {
        let path = path.display();
        return Slip::of(
            format!("the manifest {path} holds no module=vfio_pci: line"),
            format!(
                "add the approved vfio_pci module's line, \
                 module=vfio_pci:<file>:<sha256>:<srcversion>, to {path}"
            ),
        );
    }
    let (whose, remedy) = match arguments.manifest() {
        Some(path) => {
            let path = path.display();
            (
                format!("the manifest {path}"),
                format!(
                    "give {name} the approved line in {path}, unload {name}, or load the file its \
                     line names"
                ),
            )
        }
        None => (
            format!("the manifest the record {dir}/mappings holds"),
            "load the modules that manifest approves, at their recorded srcversion, unload \
                 every other of vfio, vfio_pci_core and vfio_pci, and run the release again"
                .to_string(),
        ),
    };
    Slip::of(
        format!(
            "the module {name} is loaded, or its state cannot be read, with no module={name}: line \
             in {whose}; or {whose} approves it and it is not loaded, or \
             /sys/module/{name}/srcversion reads another srcversion than its line's, or none"
        ),
        remedy,
    )
}

fn arguments(mut args: impl Iterator<Item = OsString>) -> Result<Arguments, ExitCode> {
    let (mut volume, mut eni, mut manifest) = (None, None, None::<PathBuf>);
    let (mut kind, mut serial) = (None::<DeviceKind>, None::<String>);
    let (mut peers, mut release, mut allow_no_iommu) = (Vec::<Ipv4Addr>::new(), false, false);
    let mut state_dir = None::<PathBuf>;
    let mut others = Vec::new();
    while let Some(arg) = args.next() {
        let Some(name) = arg.to_str() else {
            return Err(usage(&format!("unknown argument {}", arg.display())));
        };
        let mut value = || {
            args.next()
                .ok_or_else(|| usage(&format!("{name} needs a value")))
        };
        // A textual value must be UTF-8 and match `grammar`; `what` names it.
        let mut text = |grammar: fn(&str) -> bool, what: &str| {
            let text = value()?
                .into_string()
                .map_err(|_| usage(&format!("{name} needs UTF-8")))?;
            if grammar(&text) {
                Ok(text)
            } else {
                Err(usage(&format!("{name} needs {what}")))
            }
        };
        // A single-valued option given twice is a conflict.
        let once = |slot: bool| {
            if slot {
                Err(usage(&format!("{name} given twice")))
            } else {
                Ok(())
            }
        };
        let parsed = match name {
            "--volume" => once(volume.is_some())
                .and_then(|()| text(is_volume_id, "a volume ID"))
                .map(|v| volume = Some(v)),
            "--kind" => once(kind.is_some())
                .and_then(|()| value())
                .and_then(|v| v.into_string().map_err(|_| usage("--kind needs UTF-8")))
                .and_then(|v| {
                    DeviceKind::parse(&v)
                        .map(|parsed| kind = Some(parsed))
                        .ok_or_else(|| usage("--kind needs ebs, nvme or hdd"))
                }),
            "--serial" => once(serial.is_some())
                .and_then(|()| text(is_serial, "1 to 20 characters from ! to ~ other than ="))
                .map(|v| serial = Some(v)),
            "--eni" => once(eni.is_some())
                .and_then(|()| text(is_eni_id, "an ENI ID"))
                .map(|v| eni = Some(v)),
            "--peer" => value().and_then(|v| {
                v.into_string()
                    .ok()
                    .and_then(|v| v.parse::<Ipv4Addr>().ok())
                    .map(|ip| peers.push(ip))
                    .ok_or_else(|| usage("--peer needs an IPv4 address"))
            }),
            "--wc-manifest" => once(manifest.is_some())
                .and_then(|()| value())
                .map(|v| manifest = Some(v.into())),
            "--state-dir" => once(state_dir.is_some())
                .and_then(|()| value())
                .map(|v| state_dir = Some(v.into())),
            "--other-state-dir" => value().map(|v| others.push(PathBuf::from(v))),
            "--release" => {
                release = true;
                Ok(())
            }
            "--allow-no-iommu" => {
                allow_no_iommu = true;
                Ok(())
            }
            "--help" | "-h" => return Err(help()),
            other => Err(usage(&format!("unknown argument {other}"))),
        };
        parsed?;
    }
    let state_dir = state_dir.unwrap_or_else(|| PathBuf::from("/run/kestrike"));
    let binding = volume.is_some() || eni.is_some();
    let stated = kind.is_some() || serial.is_some();
    // Peers come with an ENI, and an ENI with at least one peer.
    let peers_fit = eni.is_some() != peers.is_empty();
    if release == binding
        || (release && (allow_no_iommu || manifest.is_some() || !peers.is_empty() || stated))
        || (binding && !peers_fit)
    {
        let code = usage("choose one action");
        explain(Some(choose_one(&Given {
            release,
            volume: volume.is_some(),
            eni: eni.is_some(),
            peers: !peers.is_empty(),
            manifest: manifest.is_some(),
            allow_no_iommu,
            kind: kind.is_some(),
            serial: serial.is_some(),
        })));
        return Err(code);
    }
    if stated && volume.is_none() {
        return Err(usage("--kind and --serial need --volume"));
    }
    if serial.is_some() && !volume.as_deref().is_some_and(is_cache_volume) {
        return Err(usage(
            "--volume with --serial needs vol or vol- followed by 1 to 17 lowercase hexadecimal digits",
        ));
    }
    // Every argument is checked before the privilege check and any effect.
    let action = match manifest {
        None if release => Action::Release,
        Some(manifest) => Action::Bind(manifest),
        None => return Err(usage("--wc-manifest is required")),
    };
    Ok(Arguments {
        action,
        volume,
        kind,
        serial,
        eni,
        peers,
        allow_no_iommu,
        state_dir,
        others,
    })
}

fn main() -> ExitCode {
    let arguments = match arguments(std::env::args_os().skip(1)) {
        Ok(arguments) => arguments,
        Err(code) => return code,
    };
    // SAFETY: reads the effective user ID.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("kestrike-bind: must run as root");
        return ExitCode::FAILURE;
    }
    let host = Host::system();
    // The in-use check walks this process's view of the process table, which
    // lists every holder of a device only in the host's PID namespace.
    match host.in_initial_pid_namespace() {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("kestrike-bind: must run in the host's PID namespace");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("kestrike-bind: cannot identify the PID namespace: {error}");
            return ExitCode::FAILURE;
        }
    }
    // A directory another user can write, at or above the state directory,
    // could swap in a planted lock or mappings file, or redirect its creation.
    if let Err(error) = prepare_state_dir(&arguments.state_dir, 0) {
        eprintln!("kestrike-bind: {error}");
        explain(state_dir_slip(&arguments.state_dir, &error));
        return ExitCode::FAILURE;
    }
    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: arguments.state_dir.clone(),
    };
    let mut approved = None;
    let result = match &arguments.action {
        Action::Release => (binder.release(&arguments.others)).map(|()| println!("released")),
        Action::Bind(manifest_path) => {
            let manifest = match WcManifest::read(manifest_path) {
                Ok(manifest) => &*approved.insert(manifest),
                Err(error) => {
                    eprintln!(
                        "kestrike-bind: write-combining manifest {}: {error}",
                        manifest_path.display()
                    );
                    explain(manifest_slip(manifest_path, &error));
                    return ExitCode::FAILURE;
                }
            };
            let root_only = |path: &Path| {
                let read = std::fs::metadata(path);
                let trusted =
                    (read.as_ref()).is_ok_and(|meta| meta.uid() == 0 && meta.mode() & 0o022 == 0);
                if !trusted {
                    eprintln!(
                        "kestrike-bind: {} must be root-owned and writable by root only",
                        path.display()
                    );
                    explain(module_file_slip(path, &read));
                }
                trusted
            };
            if !manifest
                .modules
                .iter()
                .all(|module| root_only(&module.file))
            {
                return ExitCode::FAILURE;
            }
            let metadata = match (arguments.eni.is_some())
                .then(|| Imds::connect(TOKEN_TTL))
                .transpose()
            {
                Ok(metadata) => metadata,
                Err(error) => {
                    eprintln!("kestrike-bind: instance metadata: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let request = BindRequest {
                device: arguments.device(),
                eni: (arguments.eni.as_deref())
                    .zip(metadata.as_ref())
                    .map(|(id, metadata)| EniRequest {
                        id,
                        peers: &arguments.peers,
                        metadata,
                    }),
                posture: VfioPosture {
                    allow_no_iommu: arguments.allow_no_iommu,
                },
                wc: manifest,
                others: &arguments.others,
            };
            binder
                .bind(&request)
                .map(|mappings| println!("bound {mappings:?}"))
        }
    };
    let slip =
        (result.as_ref().err()).and_then(|error| bind_slip(error, &arguments, approved.as_ref()));
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrike-bind: {error}");
            ExitCode::FAILURE
        }
    };
    explain(slip);
    code
}

#[cfg(test)]
#[path = "../bind/local_fs.rs"]
mod local_fs;

#[cfg(test)]
#[path = "../scratch.rs"]
mod scratch;

#[cfg(test)]
mod tests {
    use super::*;

    const VOLUME: &str = "vol-0123456789abcdef0";

    #[test]
    fn the_parsed_request_carries_the_stated_kind_and_serial() {
        let cases: [(&[&str], DeviceRequest<'_>); 3] = [
            (
                &[],
                DeviceRequest {
                    kind: DeviceKind::Ebs,
                    volume: VOLUME,
                    serial: None,
                },
            ),
            (
                &["--kind", "hdd"],
                DeviceRequest {
                    kind: DeviceKind::Hdd,
                    volume: VOLUME,
                    serial: None,
                },
            ),
            (
                &["--kind", "nvme", "--serial", "AWS1"],
                DeviceRequest {
                    kind: DeviceKind::Nvme,
                    volume: VOLUME,
                    serial: Some("AWS1"),
                },
            ),
        ];
        for (extra, expected) in cases {
            let args = ["--wc-manifest", "m", "--volume", VOLUME]
                .iter()
                .chain(extra);
            let parsed = arguments(args.map(OsString::from)).expect("premise: a valid request");
            assert_eq!(parsed.device(), Some(expected), "{extra:?}");
        }
    }

    const MANIFEST: &str = "/etc/kestrike/wc.manifest";
    const STATE: &str = "/run/kb";

    fn request(args: &[&str]) -> Arguments {
        arguments(args.iter().map(OsString::from)).expect("premise: a valid request")
    }

    fn bind_request(extra: &[&str]) -> Arguments {
        let base = [
            "--wc-manifest",
            MANIFEST,
            "--volume",
            VOLUME,
            "--state-dir",
            STATE,
        ];
        request(&[&base[..], extra].concat())
    }

    fn release_request(extra: &[&str]) -> Arguments {
        request(&[&["--release", "--state-dir", STATE][..], extra].concat())
    }

    fn printed(first: String, slip: Option<Slip>) -> Vec<String> {
        std::iter::once(first)
            .chain(slip.iter().flat_map(Slip::lines))
            .collect()
    }

    #[track_caller]
    fn assert_slip(lines: &[String], first: &str, cause: &[&str], remedy: &[&str]) {
        assert_eq!(lines.len(), 3, "{lines:#?}");
        assert_eq!(lines[0], first, "{lines:#?}");
        let said = |line: &str, label: &str, words: &[&str]| {
            let text = line.strip_prefix(&format!("kestrike-bind: {label}: "));
            let text = text.unwrap_or_else(|| panic!("{label}: {lines:#?}"));
            for word in words {
                assert!(text.contains(word), "{label} lacks {word:?}: {text}");
            }
        };
        said(&lines[1], "cause", cause);
        said(&lines[2], "remedy", remedy);
    }

    #[test]
    fn choose_one_action_names_each_of_its_conditions_that_holds() {
        let release = Given {
            release: true,
            peers: true,
            allow_no_iommu: true,
            ..Given::default()
        };
        let no_action = Given {
            manifest: true,
            ..Given::default()
        };
        let eni_alone = Given {
            eni: true,
            volume: true,
            ..Given::default()
        };
        let peer_alone = Given {
            volume: true,
            peers: true,
            ..Given::default()
        };
        let peer_and_no_action = Given {
            peers: true,
            ..Given::default()
        };
        let first = "kestrike-bind: choose one action; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu]; or --release; and optionally --state-dir <dir> and --other-state-dir <dir>...";
        let cases: [(&Given, &[&str], &[&str]); 5] = [
            (
                &release,
                &["--release came with --peer, --allow-no-iommu"],
                &["drop --peer, --allow-no-iommu from the release"],
            ),
            (
                &no_action,
                &["none of --release, --volume and --eni"],
                &["give --release"],
            ),
            (
                &eni_alone,
                &["--eni came with no --peer"],
                &["give --peer <ipv4>"],
            ),
            (
                &peer_alone,
                &["--peer came with no --eni"],
                &["give the --eni"],
            ),
            (
                &peer_and_no_action,
                &[
                    "none of --release, --volume and --eni",
                    "--peer came with no --eni",
                ],
                &["give --release", "give the --eni"],
            ),
        ];
        for (given, cause, remedy) in cases {
            let lines = printed(first.to_owned(), Some(choose_one(given)));
            assert_slip(&lines, first, cause, remedy);
        }
        let alone = choose_one(&eni_alone).cause;
        assert!(!alone.contains("--release"), "{alone}");
    }

    fn refused_at(path: &str, fault: StateDirFault, kind: io::ErrorKind) -> io::Error {
        io::Error::new(kind, StateDirRefusal::new(path.into(), fault))
    }

    #[test]
    fn a_refused_state_directory_names_the_path_and_the_check_it_failed() {
        let untrusted = |fault| {
            let error = refused_at(
                "/run",
                StateDirFault::Untrusted(fault),
                io::ErrorKind::PermissionDenied,
            );
            let first = format!("kestrike-bind: {error}");
            assert_eq!(
                first,
                "kestrike-bind: /run must be root's or the owner's, writable by them alone, on a local file system type"
            );
            printed(first, state_dir_slip(Path::new(STATE), &error))
        };
        let first = "kestrike-bind: /run must be root's or the owner's, writable by them alone, on a local file system type";
        let cases: [(PathFault, &[&str], &[&str]); 5] = [
            (
                PathFault::Owner(1000),
                &[
                    "/run, on the way to the state directory /run/kb,",
                    "owned by user 1000",
                ],
                &["chown root /run", "another --state-dir"],
            ),
            (
                PathFault::Writable(0o1777),
                &[
                    "/run, on the way to the state directory /run/kb,",
                    "write permission (mode 1777)",
                ],
                &["chmod go-w /run"],
            ),
            (
                PathFault::Remote,
                &["/run", "remote file system"],
                &["local file system"],
            ),
            (
                PathFault::Unread,
                &["/run", "could not be opened"],
                &["name a --state-dir"],
            ),
            (
                PathFault::Unresolved,
                &["/run/kb", "at /run", "links"],
                &["name the --state-dir"],
            ),
        ];
        for (fault, cause, remedy) in cases {
            assert_slip(&untrusted(fault), first, cause, remedy);
        }
        let own = refused_at(
            STATE,
            StateDirFault::Untrusted(PathFault::Owner(7)),
            io::ErrorKind::PermissionDenied,
        );
        let lines = printed(
            format!("kestrike-bind: {own}"),
            state_dir_slip(Path::new(STATE), &own),
        );
        assert!(
            lines[1].contains("the state directory /run/kb is owned by user 7"),
            "{lines:#?}"
        );

        let created = |errno, kind| {
            let made = StateDirFault::Create(io::Error::from_raw_os_error(errno));
            let error = refused_at(STATE, made, kind);
            printed(
                format!("kestrike-bind: {error}"),
                state_dir_slip(Path::new(STATE), &error),
            )
        };
        assert_slip(
            &created(libc::EEXIST, io::ErrorKind::AlreadyExists),
            "kestrike-bind: File exists (os error 17)",
            &["the state directory /run/kb exists and is no directory"],
            &["name a --state-dir"],
        );
        assert_slip(
            &created(libc::ENOTDIR, io::ErrorKind::NotADirectory),
            "kestrike-bind: Not a directory (os error 20)",
            &["an entry above /run/kb", "is no directory"],
            &["name a --state-dir"],
        );
        let full = created(libc::ENOSPC, io::ErrorKind::StorageFull);
        assert_eq!(
            full,
            ["kestrike-bind: No space left on device (os error 28)"]
        );
        let unread = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(state_dir_slip(Path::new(STATE), &unread), None);
    }

    fn manifest_lines(error: &WcError) -> Vec<String> {
        let path = Path::new(MANIFEST);
        let first = format!("kestrike-bind: write-combining manifest {MANIFEST}: {error}");
        printed(first, manifest_slip(path, error))
    }

    #[test]
    fn a_refused_manifest_names_the_file_and_the_condition_its_code_stands_for() {
        let file = |step, kind| WcError::ManifestFile { step, kind };
        let link = io::Error::from_raw_os_error(libc::ELOOP).kind();
        let named = "give --wc-manifest the path";
        let cases: [(WcError, &str, &[&str], &[&str]); 6] = [
            (
                file("open", io::ErrorKind::NotFound),
                "file",
                &["no file stands at /etc/kestrike/wc.manifest"],
                &[named],
            ),
            (
                file("open", link),
                "file",
                &["/etc/kestrike/wc.manifest is a symbolic link"],
                &[named],
            ),
            (
                file("read", io::ErrorKind::IsADirectory),
                "file",
                &["/etc/kestrike/wc.manifest is a directory"],
                &[named],
            ),
            (
                file("open", io::ErrorKind::PermissionDenied),
                "file",
                &["the open of /etc/kestrike/wc.manifest was denied"],
                &[named],
            ),
            (
                file("read", io::ErrorKind::InvalidData),
                "file",
                &["/etc/kestrike/wc.manifest holds bytes outside UTF-8"],
                &["kestrike-bind --help"],
            ),
            (
                file("open", io::ErrorKind::NotADirectory),
                "file",
                &["an entry above /etc/kestrike/wc.manifest"],
                &[named],
            ),
        ];
        for (error, code, cause, remedy) in cases {
            let first =
                format!("kestrike-bind: write-combining manifest {MANIFEST}: Manifest(\"{code}\")");
            assert_slip(&manifest_lines(&error), &first, cause, remedy);
        }
        let parsed = |text: &str| WcManifest::parse(text).expect_err("premise: a refused manifest");
        let fields = "kernel=k\nconfig_sha256=c\npatch=p\n";
        let module = |line: &str| parsed(&format!("{fields}{line}"));
        let cases: [(WcError, &str, &[&str], &[&str]); 10] = [
            (
                WcError::Manifest("mode"),
                "mode",
                &["group or other users write"],
                &["chmod go-w /etc/kestrike/wc.manifest"],
            ),
            (
                WcError::Manifest("owner"),
                "owner",
                &["owned by another user than root"],
                &["chown root /etc/kestrike/wc.manifest"],
            ),
            (
                parsed("kernel k\n"),
                "line",
                &["holds no ="],
                &["kestrike-bind --help"],
            ),
            (
                parsed("release=k\n"),
                "key",
                &["kernel, config_sha256, patch and module"],
                &["kestrike-bind --help"],
            ),
            (
                parsed(""),
                "kernel",
                &[
                    "the kernel= line",
                    "absent, stands twice, is empty or holds a =",
                ],
                &["one kernel= line"],
            ),
            (
                parsed("kernel=k\nconfig_sha256=\n"),
                "config_sha256",
                &["the config_sha256= line"],
                &["one config_sha256= line"],
            ),
            (
                parsed("kernel=k\nconfig_sha256=c\n"),
                "patch",
                &["the patch= line"],
                &["one patch= line"],
            ),
            (
                module("module=vfio_pci:relative.ko:abc:DEF\n"),
                "module",
                &["<name>:<file>:<sha256>:<srcversion>", "an absolute file"],
                &["in that form"],
            ),
            (
                module("module=vfio_pci:/m.ko:a=b:DEF\n"),
                "module",
                &["holds a = in its value"],
                &["take the = out"],
            ),
            (
                module("module=vfio_pci:/m.ko:abc:DEF\nmodule=vfio_pci:/n.ko:abc:DEF\n"),
                "module",
                &["the module vfio_pci stands on two module= lines"],
                &["keep one module=vfio_pci: line"],
            ),
        ];
        for (error, code, cause, remedy) in cases {
            let first =
                format!("kestrike-bind: write-combining manifest {MANIFEST}: Manifest(\"{code}\")");
            assert_slip(&manifest_lines(&error), &first, cause, remedy);
        }
        let interrupted = file("read", io::ErrorKind::Interrupted);
        assert_eq!(
            manifest_lines(&interrupted),
            [format!(
                "kestrike-bind: write-combining manifest {MANIFEST}: Manifest(\"file\")"
            )]
        );
    }

    #[test]
    fn a_module_file_names_its_absence_or_which_of_owner_and_mode_fails() {
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        let owner = unsafe { libc::geteuid() };
        let dir = scratch::own_dir(&scratch::temp_base(owner), "bind-module-file", 0o700);
        let first = |path: &Path| {
            format!(
                "kestrike-bind: {} must be root-owned and writable by root only",
                path.display()
            )
        };
        let lines = |path: &Path| {
            printed(
                first(path),
                module_file_slip(path, &std::fs::metadata(path)),
            )
        };
        let absent = dir.join("absent.ko");
        assert_slip(
            &lines(&absent),
            &first(&absent),
            &["absent.ko is absent"],
            &["module= line"],
        );
        let file = dir.join("vfio-pci.ko");
        std::fs::write(&file, b"").unwrap();
        if owner != 0 {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            let owner = lines(&file);
            assert_slip(&owner, &first(&file), &["owns it"], &["chown root"]);
            assert!(!owner[1].contains("write it"), "{owner:#?}");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
            let both = lines(&file);
            assert_slip(
                &both,
                &first(&file),
                &["owns it", "can write it (mode 0666)"],
                &["chown root", "chmod go-w"],
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn bind_lines(
        error: &BindError,
        arguments: &Arguments,
        manifest: Option<&WcManifest>,
    ) -> Vec<String> {
        printed(
            format!("kestrike-bind: {error}"),
            bind_slip(error, arguments, manifest),
        )
    }

    fn approving(modules: &str) -> WcManifest {
        WcManifest::parse(&format!("kernel=k\nconfig_sha256=c\npatch=p\n{modules}"))
            .expect("premise: a well-formed manifest")
    }

    #[test]
    fn a_kernel_refusal_names_the_comparison_that_failed_with_both_texts() {
        let refused = |mismatch| BindError::Wc(WcError::Kernel(mismatch));
        let (bind, release) = (bind_request(&[]), release_request(&[]));
        let release_text = KernelMismatch::Release {
            running: "6.12.0-other".into(),
            approved: "6.1.0-wc".into(),
        };
        let digest = KernelMismatch::Digest {
            release: "6.1.0-wc".into(),
            computed: "ab12".into(),
            approved: "cd34".into(),
        };
        let cases: [(KernelMismatch, &Arguments, &[&str], &[&str]); 6] = [
            (
                KernelMismatch::ReleaseUnread {
                    approved: "6.1.0-wc".into(),
                },
                &bind,
                &[
                    "/proc/sys/kernel/osrelease",
                    "kernel=6.1.0-wc of the manifest /etc/kestrike/wc.manifest",
                ],
                &["host's own mount namespace"],
            ),
            (
                release_text.clone(),
                &bind,
                &[
                    "release 6.12.0-other differs from kernel=6.1.0-wc of the manifest /etc/kestrike/wc.manifest",
                ],
                &[
                    "give --wc-manifest a manifest approved for 6.12.0-other",
                    "boot the kernel 6.1.0-wc",
                ],
            ),
            (
                release_text,
                &release,
                &["differs from kernel=6.1.0-wc of the manifest the record /run/kb/mappings holds"],
                &["boot the kernel 6.1.0-wc the binding was made under"],
            ),
            (
                KernelMismatch::ConfigUnread {
                    release: "6.1.0-wc".into(),
                    approved: "cd34".into(),
                },
                &bind,
                &[
                    "/boot/config-6.1.0-wc could not be read",
                    "config_sha256=cd34",
                ],
                &["install the configuration of 6.1.0-wc as /boot/config-6.1.0-wc"],
            ),
            (
                digest.clone(),
                &bind,
                &["SHA-256 of /boot/config-6.1.0-wc is ab12", "is cd34"],
                &["give --wc-manifest a manifest approved for this configuration"],
            ),
            (
                digest,
                &release,
                &["is ab12", "the record /run/kb/mappings holds is cd34"],
                &["the binding was made under"],
            ),
        ];
        for (mismatch, arguments, cause, remedy) in cases {
            let lines = bind_lines(&refused(mismatch), arguments, None);
            assert_slip(&lines, "kestrike-bind: Wc(Kernel)", cause, remedy);
        }
    }

    #[test]
    fn a_loaded_refusal_reads_the_manifest_for_vfio_pci_at_a_bind_alone() {
        let refused = |name: &str| BindError::Wc(WcError::Loaded(name.into()));
        let first = "kestrike-bind: Wc(Loaded(\"vfio_pci\"))";
        let (bind, release) = (bind_request(&[]), release_request(&[]));
        let unlined = approving("");
        let lined = approving("module=vfio_pci:/lib/vfio-pci.ko:abc:DEF\n");
        let set = [
            "is loaded, or its state cannot be read, with no module=vfio_pci: line",
            "is not loaded",
            "srcversion",
        ];
        assert_slip(
            &bind_lines(&refused("vfio_pci"), &bind, Some(&unlined)),
            first,
            &["the manifest /etc/kestrike/wc.manifest holds no module=vfio_pci: line"],
            &[
                "add the approved vfio_pci module's line",
                "to /etc/kestrike/wc.manifest",
            ],
        );
        let with_line = bind_lines(&refused("vfio_pci"), &bind, Some(&lined));
        assert_slip(
            &with_line,
            first,
            &set,
            &["/etc/kestrike/wc.manifest", "load the file its line names"],
        );
        let other = bind_lines(&refused("vfio"), &bind, Some(&unlined));
        assert_slip(
            &other,
            "kestrike-bind: Wc(Loaded(\"vfio\"))",
            &["the module vfio is loaded", "/sys/module/vfio/srcversion"],
            &["unload vfio"],
        );
        assert!(
            !other[1].contains("holds no module=vfio_pci: line"),
            "{other:#?}"
        );
        let recorded = bind_lines(&refused("vfio_pci"), &release, None);
        assert_slip(
            &recorded,
            first,
            &[
                "the manifest the record /run/kb/mappings holds",
                "is not loaded",
            ],
            &[
                "load the modules that manifest approves",
                "run the release again",
            ],
        );
    }

    #[test]
    fn a_module_posture_or_request_refusal_names_its_set_and_its_input() {
        let bind = bind_request(&[]);
        let manifest = approving("module=vfio:/lib/vfio.ko:abc:DEF\n");
        assert_slip(
            &bind_lines(
                &BindError::Wc(WcError::Module("vfio".into())),
                &bind,
                Some(&manifest),
            ),
            "kestrike-bind: Wc(Module(\"vfio\"))",
            &[
                "the file /lib/vfio.ko of the module=vfio: line",
                "could not be read",
                "is not abc",
                "not DEF",
            ],
            &[
                "correct the module=vfio: line of /etc/kestrike/wc.manifest",
                "sha256sum /lib/vfio.ko",
            ],
        );
        let set = [
            "/sys/class/iommu",
            "enable_unsafe_noiommu_mode",
            "no guest IOMMU",
            "reads Y",
            "vfio-pci",
        ];
        for (extra, carried) in [
            (&[][..], "carries no --allow-no-iommu"),
            (&["--allow-no-iommu"], "carries --allow-no-iommu"),
        ] {
            let lines = bind_lines(&BindError::Posture, &bind_request(extra), None);
            assert_slip(
                &lines,
                "kestrike-bind: Posture",
                &set,
                &["load vfio-pci", "set the parameter"],
            );
            assert!(lines[1].contains(carried), "{lines:#?}");
        }
        let many: Vec<String> = (0..=MAX_PEERS)
            .map(|n| format!("10.{}.{}.1", n >> 8, n & 0xff))
            .collect();
        let mut args = vec!["--wc-manifest", MANIFEST, "--eni", "eni-0123456789abcdef0"];
        args.extend(many.iter().flat_map(|peer| ["--peer", peer.as_str()]));
        assert_slip(
            &bind_lines(&BindError::Request, &request(&args), None),
            "kestrike-bind: Request",
            &["gives 65536 --peer addresses, more than 65535"],
            &["give at most 65535 --peer addresses"],
        );
        let few = bind_request(&[]);
        assert_eq!(
            bind_lines(&BindError::Request, &few, None),
            ["kestrike-bind: Request"]
        );
    }

    #[test]
    fn already_bound_answers_a_live_binding_a_wrong_directory_and_an_earlier_boot() {
        let arguments = bind_request(&["--other-state-dir", "/run/b"]);
        let lines = bind_lines(&BindError::AlreadyBound, &arguments, None);
        assert_slip(
            &lines,
            "kestrike-bind: AlreadyBound",
            &[
                "an entry other than a symbolic link stands at /run/kb/mappings",
                "neither its contents nor its boot",
            ],
            &[
                "where it records a binding of this boot, release it with kestrike-bind --release --state-dir /run/kb --other-state-dir /run/b;",
                "where this bind belongs to another directory, give that one as --state-dir",
                "refuses it as Mappings(Boot), a record of an earlier boot, escalate",
            ],
        );
        for word in ["remove", "delete", "rm ", "unlink"] {
            assert!(!lines[2].contains(word), "{word}: {lines:#?}");
        }
    }

    #[test]
    fn an_absent_record_or_directory_names_the_state_directory_and_the_others() {
        let absent = || BindError::Mappings(MappingsError::Io(io::ErrorKind::NotFound.into()));
        let first = "kestrike-bind: Mappings(Io(Kind(NotFound)))";
        let others = ["--other-state-dir", "/run/b", "--other-state-dir", "/run/c"];
        assert_slip(
            &bind_lines(&absent(), &release_request(&[]), None),
            first,
            &["the state directory /run/kb holds no record named mappings"],
            &["give --state-dir the directory the bind was made with"],
        );
        let both = bind_lines(&absent(), &release_request(&others), None);
        assert_slip(
            &both,
            first,
            &[
                "/run/kb holds no record named mappings",
                "an --other-state-dir names no directory: /run/b, /run/c",
            ],
            &["--state-dir", "--other-state-dir"],
        );
        let bound = bind_lines(&absent(), &bind_request(&others), None);
        assert_slip(
            &bound,
            first,
            &["names no directory: /run/b, /run/c"],
            &["--other-state-dir"],
        );
        assert!(!bound[1].contains("record named mappings"), "{bound:#?}");
        assert_eq!(bind_lines(&absent(), &bind_request(&[]), None), [first]);
        let replaced = BindError::Mappings(MappingsError::Format("state directory"));
        assert_slip(
            &bind_lines(&replaced, &bind_request(&others), None),
            "kestrike-bind: Mappings(Format(\"state directory\"))",
            &[
                "an --other-state-dir names an entry that is no directory",
                "/run/b, /run/c",
            ],
            &["give each --other-state-dir"],
        );
        let denied = BindError::Mappings(MappingsError::Io(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(bind_lines(&denied, &release_request(&[]), None).len(), 1);
    }

    #[test]
    fn an_identity_refusal_names_the_volume_kind_or_serial_to_correct() {
        let bind = bind_request(&[]);
        let stated = bind_request(&["--kind", "nvme", "--serial", "AWS1"]);
        type Case<'a> = (
            IdentityError,
            &'a Arguments,
            &'a str,
            &'a [&'a str],
            &'a [&'a str],
        );
        let cases: [Case<'_>; 7] = [
            (
                IdentityError::NotFound,
                &bind,
                "kestrike-bind: identity: not-found",
                &[
                    "carries the serial vol0123456789abcdef0, the --volume vol-0123456789abcdef0 in its vol form",
                ],
                &["give the --volume"],
            ),
            (
                IdentityError::NotFound,
                &stated,
                "kestrike-bind: identity: not-found",
                &["carries the serial the --serial AWS1"],
                &["--serial"],
            ),
            (
                IdentityError::Duplicate,
                &stated,
                "kestrike-bind: identity: duplicate",
                &["more than one NVMe controller", "AWS1"],
                &["give the --kind and --serial"],
            ),
            (
                IdentityError::KindModel {
                    kind: DeviceKind::Nvme,
                    read: Some("Amazon Elastic Block Store".into()),
                },
                &stated,
                "kestrike-bind: identity: kind-model kind=nvme model=\"Amazon Elastic Block Store\"",
                &["model \"Amazon Elastic Block Store\" is no model of --kind nvme"],
                &["give the --kind"],
            ),
            (
                IdentityError::KindPci {
                    kind: DeviceKind::Hdd,
                    read: Some((0x1d0f, 0xcd01)),
                },
                &stated,
                "kestrike-bind: identity: kind-pci kind=hdd pci=1d0f:cd01",
                &["PCI pair 1d0f:cd01 is no pair of --kind hdd"],
                &["give the --kind"],
            ),
            (
                IdentityError::SerialStated {
                    kind: DeviceKind::Ebs,
                },
                &stated,
                "kestrike-bind: identity: serial-stated kind=ebs",
                &["gives --serial", "--kind ebs", "volume ID"],
                &["drop --serial"],
            ),
            (
                IdentityError::SerialMissing {
                    kind: DeviceKind::Nvme,
                },
                &bind,
                "kestrike-bind: identity: serial-missing kind=nvme",
                &["under --kind nvme", "--serial", "gives none"],
                &["give --serial"],
            ),
        ];
        for (error, arguments, first, cause, remedy) in cases {
            assert_slip(
                &bind_lines(&BindError::Identity(error), arguments, None),
                first,
                cause,
                remedy,
            );
        }
        let unread = IdentityError::KindModel {
            kind: DeviceKind::Nvme,
            read: None,
        };
        assert_eq!(
            bind_lines(&BindError::Identity(unread), &stated, None),
            ["kestrike-bind: identity: kind-model kind=nvme model=unreadable"]
        );
    }

    #[test]
    fn an_eni_refusal_names_the_eni_or_peer_to_correct() {
        let args = [
            "--wc-manifest",
            MANIFEST,
            "--eni",
            "eni-0123456789abcdef0",
            "--peer",
            "10.0.0.2",
        ];
        let eni = request(&args);
        let cases: [(EniError, &str, &[&str], &[&str]); 3] = [
            (
                EniError::NotFound,
                "kestrike-bind: Eni(NotFound)",
                &["lists no interface eni-0123456789abcdef0"],
                &["give the --eni"],
            ),
            (
                EniError::Primary,
                "kestrike-bind: Eni(Primary)",
                &["--eni eni-0123456789abcdef0 is the instance's primary interface"],
                &["give the --eni"],
            ),
            (
                EniError::NextHop(Ipv4Addr::new(10, 0, 0, 1)),
                "kestrike-bind: Eni(NextHop(10.0.0.1))",
                &["the next hop 10.0.0.1 toward the --peer addresses 10.0.0.2"],
                &["give --peer addresses"],
            ),
        ];
        for (error, first, cause, remedy) in cases {
            assert_slip(
                &bind_lines(&BindError::Eni(error), &eni, None),
                first,
                cause,
                remedy,
            );
        }
    }

    #[test]
    fn a_refusal_of_the_host_s_state_prints_its_first_line_alone() {
        let bind = bind_request(&[]);
        let alone: [(BindError, &str); 10] = [
            (BindError::Changed, "kestrike-bind: Changed"),
            (BindError::Group, "kestrike-bind: Group"),
            (BindError::Host, "kestrike-bind: Host"),
            (BindError::VfioInUse, "kestrike-bind: VfioInUse"),
            (
                BindError::Lock(io::ErrorKind::WouldBlock.into()),
                "kestrike-bind: Lock(Kind(WouldBlock))",
            ),
            (
                BindError::RecordChanged {
                    state_dir: "/run/b".into(),
                },
                "kestrike-bind: RecordChanged { state_dir: \"/run/b\" }",
            ),
            (
                BindError::Identity(IdentityError::InUse("nvme1n1".into())),
                "kestrike-bind: identity: in-use device=nvme1n1",
            ),
            (
                BindError::Eni(EniError::Management),
                "kestrike-bind: Eni(Management)",
            ),
            (
                BindError::Wc(WcError::Interface("iommu")),
                "kestrike-bind: Wc(Interface(\"iommu\"))",
            ),
            (
                BindError::Mappings(MappingsError::Boot),
                "kestrike-bind: Mappings(Boot)",
            ),
        ];
        for (error, first) in alone {
            assert_eq!(bind_lines(&error, &bind, None), [first]);
        }
    }
}
