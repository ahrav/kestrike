//! `kestrike-bind` binds the configured volume's NVMe controller, the
//! dataplane ENI, or both to `vfio-pci` for Kestrike, or releases them back
//! to their kernel drivers. `crates/kestrike/help/kestrike-bind.md` lists
//! usage and requirements for binding and release.
//!
//! Argument parsing precedes the privilege check.
//!
#![doc = include_str!("../../help/kestrike-bind.md")]

use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kestrike::bind::{
    BindRequest, Binder, DeviceKind, DeviceRequest, EniRequest, Host, Imds, SysfsKernel,
    VfioPosture, WcManifest, is_cache_volume, is_eni_id, is_serial, is_volume_id,
    prepare_state_dir,
};

/// Seconds the metadata session token stays valid: past the slowest bind, whose next-hop solicitations run five rounds of one second.
const TOKEN_TTL: u32 = 3600;

/// The usage and requirements `--help` prints.
const HELP: &str = include_str!("../../help/kestrike-bind.md");

/// Blocks `SIGXFSZ` on the calling thread, so a write past the file size
/// limit fails with `EFBIG`.
fn file_size_signal_blocked() -> bool {
    // SAFETY: `set` is a zeroed `sigset_t` that `sigemptyset` initializes
    // before `sigaddset` and `pthread_sigmask` read it, a null old mask is
    // valid, and `pthread_sigmask` changes the calling thread's mask alone.
    unsafe {
        let mut set = std::mem::zeroed::<libc::sigset_t>();
        libc::sigemptyset(&mut set) == 0
            && libc::sigaddset(&mut set, libc::SIGXFSZ) == 0
            && libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) == 0
    }
}

/// If `file_size_signal_blocked()` succeeds, `eprintln!` attempts one line
/// on standard error and ignores the write's error, so the caller's exit
/// status stands.
macro_rules! eprintln {
    ($($line:tt)*) => {{
        use std::io::Write as _;
        if file_size_signal_blocked() {
            let _ = writeln!(std::io::stderr().lock(), $($line)*);
        }
    }};
}

/// If `file_size_signal_blocked()` succeeds, `println!` attempts one line
/// on standard output and ignores the write's error.
macro_rules! println {
    ($($line:tt)*) => {{
        use std::io::Write as _;
        if file_size_signal_blocked() {
            let _ = writeln!(std::io::stdout().lock(), $($line)*);
        }
    }};
}

/// `help` uses `File` to surface stdout write errors, `EBADF` and `EFBIG`
/// included, and returns exit status 1 on a stdout error regardless of the
/// stderr write result.
fn help() -> ExitCode {
    use std::io::Write;
    use std::os::fd::AsFd;
    if !file_size_signal_blocked() {
        return ExitCode::FAILURE;
    }
    let written = (std::io::stdout().as_fd().try_clone_to_owned())
        .map(std::fs::File::from)
        .and_then(|mut out| out.write_all(HELP.as_bytes()));
    match written {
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
                    return ExitCode::FAILURE;
                }
            };
            let root_only = |path: &Path| {
                let trusted = std::fs::metadata(path)
                    .is_ok_and(|meta| meta.uid() == 0 && meta.mode() & 0o022 == 0);
                if !trusted {
                    eprintln!(
                        "kestrike-bind: {} must be root-owned and writable by root only",
                        path.display()
                    );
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
                wc: &manifest,
                others: &arguments.others,
            };
            binder
                .bind(&request)
                .map(|mappings| println!("bound {mappings:?}"))
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestrike-bind: {error}");
            ExitCode::FAILURE
        }
    }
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
}
