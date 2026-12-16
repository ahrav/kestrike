#![doc = include_str!("kestrike-bind.md")]

use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kestrike::bind::{
    BindError, BindRequest, Binder, DeviceKind, DeviceRequest, EniRequest, Host, Imds,
    MappingsError, SysfsKernel, VfioPosture, WcError, WcManifest, is_cache_volume, is_eni_id,
    is_serial, is_volume_id, prepare_state_dir,
};

/// The text `--help` prints: the module's own comment.
const HELP: &str = include_str!("kestrike-bind.md");

/// Seconds the metadata session token stays valid: past the slowest bind, whose next-hop solicitations run five rounds of one second.
const TOKEN_TTL: u32 = 3600;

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

fn help() -> ExitCode {
    print!("{HELP}");
    ExitCode::SUCCESS
}

/// What the code of a refusal leaves unsaid: the condition that failed and
/// the act that answers it.
#[derive(Debug, PartialEq, Eq)]
struct Advice {
    cause: String,
    next: String,
}

impl Advice {
    fn of(cause: impl Into<String>, next: impl Into<String>) -> Option<Self> {
        Some(Self {
            cause: cause.into(),
            next: next.into(),
        })
    }
}

/// Prints the two lines of `advice` behind the code of a refusal.
fn explain(advice: Option<Advice>) {
    if let Some(Advice { cause, next }) = advice {
        eprintln!("kestrike-bind: cause: {cause}");
        eprintln!("kestrike-bind: next: {next}");
    }
}

/// The advice for a manifest [`WcManifest::read`] refused: `Manifest` names
/// the file's own fault as `file`, `mode` or `owner`, and otherwise the
/// line the parse stopped at.
fn manifest_advice(error: &WcError) -> Option<Advice> {
    let WcError::Manifest(field) = error else {
        return None;
    };
    let lines = "write the manifest's lines as kestrike-bind --help states them";
    match *field {
        "file" => Advice::of(
            "the path names no file the tool can open and read as UTF-8 text: it is absent, a \
             directory or a symbolic link, or its read fails",
            "name the manifest's own regular file",
        ),
        "mode" => Advice::of(
            "the manifest is writable by its group or by other users",
            "remove those write bits, as chmod go-w does",
        ),
        "owner" => Advice::of(
            "the manifest is owned by another user than root",
            "give the file to root, as chown root does",
        ),
        "line" => Advice::of("a line that is not whitespace alone holds no =", lines),
        "key" => Advice::of(
            "the key of a line is none of kernel, config_sha256, patch and module",
            lines,
        ),
        "kernel" | "config_sha256" | "patch" => Advice::of(
            format!(
                "the {field}= line is absent or stands twice, or its value is empty or holds a ="
            ),
            lines,
        ),
        "module" => Advice::of(
            "a module= line is not <name>:<file>:<sha256>:<srcversion> with a name of letters, \
             digits and _ and an absolute file, or its value holds a =, or it names a module a \
             second time",
            lines,
        ),
        _ => None,
    }
}

/// The advice for a refusal of a bind or a release that the command's own
/// inputs cause. `manifest` is the manifest a bind read, which shows whether
/// a module that `Loaded` names has a line; a release reads its manifest
/// from the record and passes none.
fn advice(
    error: &BindError,
    arguments: &Arguments,
    manifest: Option<&WcManifest>,
) -> Option<Advice> {
    let dir = arguments.state_dir.display();
    let release = matches!(arguments.action, Action::Release);
    let whose = if release {
        "the record's manifest"
    } else {
        "the manifest"
    };
    match error {
        BindError::AlreadyBound => Advice::of(
            format!(
                "the state directory {dir} holds an entry named mappings, the record of a bind"
            ),
            format!(
                "release that bind first: kestrike-bind --release --state-dir {dir}, with the \
                 same --other-state-dir arguments"
            ),
        ),
        BindError::Mappings(MappingsError::Io(error))
            if error.kind() == std::io::ErrorKind::NotFound =>
        {
            let other = "a directory that --other-state-dir names does not exist";
            let own = format!(
                "the state directory {dir} holds no entry named mappings, so it records no bind"
            );
            let existing = "give each --other-state-dir a directory that exists";
            let recorded = "give --state-dir the directory the bind was made with";
            match (release, arguments.others.is_empty()) {
                (true, true) => Advice::of(own, recorded),
                (true, false) => Advice::of(
                    format!("{own}, or {other}"),
                    format!(
                        "list {dir} and each --other-state-dir directory; {recorded}, and {existing}"
                    ),
                ),
                (false, _) => Advice::of(other, existing),
            }
        }
        BindError::Mappings(MappingsError::Version) => Advice::of(
            format!(
                "a mappings file, in {dir} or in a directory that --other-state-dir names, holds \
                 no format= line of the format this build writes: another build wrote it, or it \
                 is no record of a bind"
            ),
            "read that file, and release a binding with the build that wrote its record",
        ),
        BindError::Wc(WcError::Kernel) => Advice::of(
            format!(
                "the running kernel's release is not the kernel of {whose}, or the SHA-256 of \
                 /boot/config-<release> is not its config_sha256, or one of the two cannot be read"
            ),
            "compare uname -r and sha256sum /boot/config-$(uname -r) with those two values",
        ),
        BindError::Wc(WcError::Loaded(name)) => {
            let listed = manifest.map(|manifest| manifest.modules.iter().any(|m| &m.name == name));
            let attribute = format!("/sys/module/{name}/srcversion");
            match listed {
                Some(false) if name == "vfio_pci" => Advice::of(
                    "the manifest holds no module=vfio_pci: line",
                    "add the line of the approved vfio_pci module, as kestrike-bind --help \
                     states it",
                ),
                Some(false) => Advice::of(
                    format!(
                        "the module {name} is loaded, or its state cannot be read, and the \
                         manifest holds no module={name}: line"
                    ),
                    format!("add the line of the approved {name} module, or unload the module"),
                ),
                Some(true) => Advice::of(
                    format!(
                        "the module {name} is not loaded, or {attribute} is not the srcversion \
                         of its line in the manifest"
                    ),
                    format!(
                        "load the file that the module={name}: line names, then compare \
                         {attribute} with the line"
                    ),
                ),
                None => Advice::of(
                    format!(
                        "the record's manifest holds no line for the module {name}, or \
                         {attribute} reads another srcversion than its line, or none"
                    ),
                    format!("compare {attribute} with the wc.modules line of {dir}/mappings"),
                ),
            }
        }
        _ => None,
    }
}

/// Parses the command line. `Err` holds the status the process exits with
/// ahead of every check and effect: 2 behind the usage line of a request
/// that fails its validation, 0 behind the help text.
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
        return Err(usage("choose one action"));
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
        return ExitCode::FAILURE;
    }
    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: arguments.state_dir.clone(),
    };
    // The manifest a bind read, kept past the bind for the advice on its refusal.
    let mut approved = None;
    let result = match &arguments.action {
        Action::Release => (binder.release(&arguments.others)).map(|()| println!("released")),
        Action::Bind(manifest_path) => {
            let manifest = match WcManifest::read(manifest_path) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!(
                        "kestrike-bind: write-combining manifest {}: {error:?}",
                        manifest_path.display()
                    );
                    explain(manifest_advice(&error));
                    return ExitCode::FAILURE;
                }
            };
            let manifest = &*approved.insert(manifest);
            let root_only = |path: &Path| {
                let read = std::fs::metadata(path);
                let trusted =
                    (read.as_ref()).is_ok_and(|meta| meta.uid() == 0 && meta.mode() & 0o022 == 0);
                if !trusted {
                    eprintln!(
                        "kestrike-bind: {} must be root-owned and writable by root only",
                        path.display()
                    );
                }
                if let Err(error) = read {
                    explain(Advice::of(
                        format!("the module file {} cannot be read: {error}", path.display()),
                        "name the module's uncompressed file by its absolute path in the \
                         module= line",
                    ));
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
    let advised =
        (result.as_ref().err()).and_then(|error| advice(error, &arguments, approved.as_ref()));
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrike-bind: {error}");
            ExitCode::FAILURE
        }
    };
    explain(advised);
    code
}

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

    fn request(args: &[&str]) -> Arguments {
        arguments(args.iter().map(OsString::from)).expect("premise: a valid request")
    }

    fn manifest(modules: &str) -> WcManifest {
        WcManifest::parse(&format!("kernel=k\nconfig_sha256=c\npatch=p\n{modules}"))
            .expect("premise: a well-formed manifest")
    }

    /// The advice of `AlreadyBound` holds the release of the state directory
    /// the request named, so the line can be run as printed.
    #[test]
    fn a_taken_state_directory_is_named_with_the_release_that_frees_it() {
        let bind = request(&[
            "--wc-manifest",
            "m",
            "--volume",
            VOLUME,
            "--state-dir",
            "/run/own",
        ]);
        let advised = advice(&BindError::AlreadyBound, &bind, None).expect("advice");
        assert!(advised.cause.contains("/run/own"), "{advised:?}");
        assert!(
            advised
                .next
                .contains("kestrike-bind --release --state-dir /run/own"),
            "{advised:?}"
        );
    }

    /// `NotFound` under `Mappings` has two sources, the state directory's
    /// own record at a release and a directory of `--other-state-dir` at a
    /// bind or a release. The request shows which of them can stand, and the
    /// cause names those alone.
    #[test]
    fn an_absent_record_is_told_from_an_absent_other_directory_by_the_request() {
        let absent = || BindError::Mappings(MappingsError::Io(std::io::ErrorKind::NotFound.into()));
        let own = "holds no entry named mappings";
        let other = "a directory that --other-state-dir names does not exist";
        let cases: [(&[&str], bool, bool); 3] = [
            (&["--release"], true, false),
            (&["--release", "--other-state-dir", "/run/b"], true, true),
            (
                &[
                    "--wc-manifest",
                    "m",
                    "--volume",
                    VOLUME,
                    "--other-state-dir",
                    "/run/b",
                ],
                false,
                true,
            ),
        ];
        for (args, names_own, names_other) in cases {
            let cause = advice(&absent(), &request(args), None)
                .expect("advice")
                .cause;
            assert_eq!(cause.contains(own), names_own, "{args:?}: {cause}");
            assert_eq!(cause.contains(other), names_other, "{args:?}: {cause}");
        }
        let denied = BindError::Mappings(MappingsError::Io(
            std::io::ErrorKind::PermissionDenied.into(),
        ));
        assert_eq!(advice(&denied, &request(&["--release"]), None), None);
    }

    /// `Loaded` names a module for three conditions. The manifest a bind
    /// read tells a module with no line from one whose line the loaded
    /// module does not meet; a release, which holds no manifest, names the
    /// record.
    #[test]
    fn a_module_the_manifest_omits_is_told_from_one_that_is_not_loaded() {
        let bind = request(&["--wc-manifest", "m", "--volume", VOLUME]);
        let refused = |name: &str| BindError::Wc(WcError::Loaded(name.to_owned()));
        let approved = manifest("module=vfio_pci:/lib/vfio-pci.ko:abc:DEF\n");
        let cause = |name: &str, manifest: Option<&WcManifest>, arguments: &Arguments| {
            (advice(&refused(name), arguments, manifest).expect("advice")).cause
        };
        assert_eq!(
            cause("vfio_pci", Some(&manifest("")), &bind),
            "the manifest holds no module=vfio_pci: line"
        );
        let unloaded = cause("vfio_pci", Some(&approved), &bind);
        assert!(
            unloaded.starts_with("the module vfio_pci is not loaded"),
            "{unloaded}"
        );
        let unapproved = cause("vfio", Some(&approved), &bind);
        assert!(
            unapproved.contains("holds no module=vfio: line"),
            "{unapproved}"
        );
        let recorded = cause("vfio_pci", None, &request(&["--release"]));
        assert!(recorded.starts_with("the record's manifest"), "{recorded}");
    }

    /// Each code the manifest's reader and parser return has advice of its
    /// own, and a code they do not return has none. The parser's codes come
    /// from the parser, so a code it renames loses its advice here.
    #[test]
    fn each_code_of_a_refused_manifest_has_a_cause_of_its_own() {
        let parsed = |text: &str| WcManifest::parse(text).expect_err("premise: a refused manifest");
        let refusals = [
            WcError::Manifest("file"),
            WcError::Manifest("mode"),
            WcError::Manifest("owner"),
            parsed("kernel k\n"),
            parsed("release=k\n"),
            parsed(""),
            parsed("kernel=k\n"),
            parsed("kernel=k\nconfig_sha256=c\n"),
            parsed("kernel=k\nconfig_sha256=c\npatch=p\nmodule=vfio_pci:relative.ko:abc:DEF\n"),
        ];
        let causes: Vec<String> = refusals
            .iter()
            .map(|refusal| {
                manifest_advice(refusal)
                    .unwrap_or_else(|| panic!("{refusal:?}"))
                    .cause
            })
            .collect();
        for (at, cause) in causes.iter().enumerate() {
            assert!(!causes[..at].contains(cause), "{:?}: {cause}", refusals[at]);
        }
        assert_eq!(manifest_advice(&WcError::Manifest("other")), None);
        assert_eq!(manifest_advice(&WcError::Kernel), None);
    }

    /// A refusal that no input of the command causes prints its code alone.
    #[test]
    fn a_refusal_outside_the_command_s_inputs_has_no_advice() {
        let bind = request(&["--wc-manifest", "m", "--volume", VOLUME]);
        for refusal in [BindError::Changed, BindError::Posture, BindError::Host] {
            assert_eq!(advice(&refusal, &bind, None), None, "{refusal:?}");
        }
    }
}
