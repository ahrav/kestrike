//! `kestrike-bind` binds the configured volume's NVMe controller, the
//! dataplane ENI, or both to `vfio-pci` for Kestrike, or releases them back
//! to their kernel drivers. `crates/kestrike/help/kestrike-bind.md` lists
//! usage and requirements for binding and release.
//!
//! Argument parsing precedes the privilege check.
//!
//! The tool exits 0 where `--help` printed the help text or a bind or a
//! release completed, 2 for a usage refusal, and 1 for every other refusal
//! or failure, including a failed help write. A failed diagnostic or
//! verdict write preserves the exit status.
//!
#![doc = include_str!("../../help/kestrike-bind.md")]

use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kestrike::bind::{
    BindRequest, Binder, DeviceKind, DeviceRequest, EniRequest, Host, Imds, KEPT_ACT, KeptStaging,
    SysfsKernel, VfioPosture, WcManifest, is_cache_volume, is_eni_id, is_serial, is_volume_id,
    prepare_state_dir,
};

/// Seconds the metadata session token stays valid. A bind that names a volume and an ENI reads the service
/// for the ENI a second time behind the volume's second check and its move, and that check is the longest
/// part of a bind: three readings of the processes that each wait through up to 300 windows of one pass and
/// 100 ms, 90 seconds of waiting with the time of 900 passes on top. The token outlasts that check while
/// its passes average under 3.9 seconds.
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
        "kestrike-bind: {message}; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu]; or --release; and optionally --state-dir <dir> and --other-state-dir <dir>...; --help prints the usage and requirements"
    );
    ExitCode::from(2)
}

/// `result` alone determines the exit status: 0 for `Ok`, 1 for `Err`.
///
/// After the bind or the release returns, `ended` ignores `SIGXFSZ`, so a write past the file size limit returns
/// an error and the process keeps the operation's exit status. If setting the `SIGXFSZ` disposition fails, `ended`
/// returns the operation's status before writing output.
fn ended(
    result: Result<String, impl std::fmt::Display>,
    kept: impl IntoIterator<Item = impl std::fmt::Display>,
    shared: impl FnOnce() -> bool + Send + 'static,
) -> u8 {
    let status = match result {
        Ok(_) => 0,
        Err(_) => 1,
    };
    if [libc::SIGXFSZ, libc::SIGTTOU]
        .into_iter()
        .any(|signal| ignored(signal).is_err())
    {
        return status;
    }
    let mut lines: String = kept
        .into_iter()
        .map(|kept| format!("kestrike-bind: owner lock: {kept}\n"))
        .collect();
    if let Err(error) = &result {
        lines.push_str(&format!("kestrike-bind: {error}\n"));
    }
    let verdict = result.map_or_else(|_| String::new(), |verdict| format!("{verdict}\n"));
    let both = !verdict.is_empty() && !lines.is_empty();
    if both && bounded(shared) == Some(true) {
        bounded(move || {
            written(std::io::stdout(), &verdict);
            written(std::io::stderr(), &lines);
        });
        return status;
    }
    if !lines.is_empty() {
        bounded(move || written(std::io::stderr(), &lines));
    }
    if !verdict.is_empty() {
        bounded(move || written(std::io::stdout(), &verdict));
    }
    status
}

fn ignored(signal: libc::c_int) -> std::io::Result<()> {
    // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of `signal`
    // alone.
    match unsafe { libc::signal(signal, libc::SIG_IGN) } {
        libc::SIG_ERR => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

fn one_pipe() -> bool {
    use std::os::fd::AsFd as _;
    use std::os::unix::fs::FileTypeExt as _;
    let pipe = |stream: std::os::fd::BorrowedFd<'_>| {
        let meta = std::fs::File::from(stream.try_clone_to_owned().ok()?)
            .metadata()
            .ok()?;
        (meta.file_type().is_fifo()).then(|| (meta.dev(), meta.ino()))
    };
    let (output, errors) = (std::io::stdout(), std::io::stderr());
    match (pipe(output.as_fd()), pipe(errors.as_fd())) {
        (Some(output), Some(errors)) => output == errors,
        _ => false,
    }
}

const PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

/// Owns the handle of each helper that outlasted [`PATIENCE`]; a later timeout joins the ones that have finished.
static HELPERS: kept_threads::Kept<()> = kept_threads::Kept::new();

fn bounded<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, wait) = std::sync::mpsc::sync_channel(1);
    let helper = std::thread::Builder::new().name("kestrike-bind-end".to_owned());
    #[expect(
        clippy::disallowed_methods,
        reason = "kestrike-bind's entry point runs outside simulation, and the helper bounds its wait on the stream"
    )]
    let helper = helper
        .spawn(move || {
            let _ = done.send(work());
        })
        .ok()?;
    let value = wait.recv_timeout(PATIENCE);
    match value {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            HELPERS.keep_and_join_finished(Some(helper), kept_threads::forget_payload);
        }
        _ => kept_threads::forget_payload(helper.join()),
    }
    value.ok()
}

#[expect(
    clippy::disallowed_methods,
    reason = "kestrike-bind's entry point runs outside simulation, and the deadline bounds the helper's wait for room"
)]
fn written(stream: impl std::os::fd::AsFd, text: &str) {
    use std::os::fd::AsRawFd as _;
    let Ok(sink) = stream.as_fd().try_clone_to_owned() else {
        return;
    };
    let mut sink = std::fs::File::from(sink);
    let until = std::time::Instant::now() + PATIENCE;
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
        match std::io::Write::write(&mut sink, rest) {
            Ok(0) => return,
            Ok(taken) => rest = &rest[taken..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                let left = until.saturating_duration_since(std::time::Instant::now());
                let wait = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
                let mut descriptor = libc::pollfd {
                    fd: sink.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                };
                // SAFETY: `descriptor` is one initialized `pollfd` that names this file's open descriptor, and `poll`
                // reads and writes that one entry.
                if wait == 0 || unsafe { libc::poll(&raw mut descriptor, 1, wait) } == 0 {
                    return;
                }
            }
            Err(_) => return,
        }
    }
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
    let (result, kept) = match &arguments.action {
        Action::Release => {
            let (released, kept) = binder.release_kept(&arguments.others);
            (released.map(|()| "released".to_owned()), kept)
        }
        Action::Bind(manifest_path) => {
            let manifest = match WcManifest::read(manifest_path) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!(
                        "kestrike-bind: write-combining manifest {}: {error}",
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
            let (bound, kept) = binder.bind_kept(&request);
            (bound.map(|mappings| format!("bound {mappings:?}")), kept)
        }
    };
    let report = located(&kept, &arguments.state_dir);
    ExitCode::from(ended(result, report, one_pipe))
}

fn located<'a>(
    kept: &'a [KeptStaging],
    state_dir: &'a Path,
) -> impl Iterator<Item = impl std::fmt::Display + 'a> {
    kept.iter()
        .map(move |kept| kept.located(state_dir, KEPT_ACT))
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

    #[test]
    fn a_bind_of_a_volume_and_an_eni_takes_a_stated_kind_a_stated_serial_and_both() {
        const ENI: &str = "eni-0123456789abcdef0";
        let cases: [(&[&str], DeviceKind, Option<&str>); 3] = [
            (&["--kind", "nvme"], DeviceKind::Nvme, None),
            (&["--serial", "AWS1"], DeviceKind::Ebs, Some("AWS1")),
            (
                &["--kind", "hdd", "--serial", "AWS1"],
                DeviceKind::Hdd,
                Some("AWS1"),
            ),
        ];
        for (stated, kind, serial) in cases {
            let args = [
                "--wc-manifest",
                "m",
                "--volume",
                VOLUME,
                "--eni",
                ENI,
                "--peer",
                "10.0.0.2",
            ]
            .iter()
            .chain(stated);
            let parsed = arguments(args.map(OsString::from))
                .expect("a bind of a volume and an ENI takes the statement");
            let device = DeviceRequest {
                kind,
                volume: VOLUME,
                serial,
            };
            assert_eq!(parsed.device(), Some(device), "{stated:?}");
            assert_eq!(parsed.eni.as_deref(), Some(ENI), "{stated:?}");
            assert_eq!(parsed.peers, [Ipv4Addr::new(10, 0, 0, 2)], "{stated:?}");
        }
    }

    const REPORT_CHILD: &str = "KESTRIKE_BIND_REPORT_CHILD";
    const KEPT: [&str; 2] = ["a kept entry", "another kept entry"];
    const KEPT_LINES: &str =
        "kestrike-bind: owner lock: a kept entry\nkestrike-bind: owner lock: another kept entry\n";

    /// Runs the test `id` of this executable as a child with `REPORT_CHILD` set to `scenario` and standard error on
    /// `stderr`, and returns the child's exit status and standard output within 60 seconds.
    fn child(
        id: &str,
        scenario: &str,
        stderr: impl Into<std::process::Stdio>,
    ) -> (std::process::ExitStatus, String) {
        let piped = std::process::Stdio::piped();
        let (status, _, mut child) = child_onto(id, scenario, piped, stderr);
        let mut stdout = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut stdout).unwrap();
        (status, stdout)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the case bounds its wait for a child process with host time"
    )]
    fn child_onto(
        id: &str,
        scenario: &str,
        stdout: impl Into<std::process::Stdio>,
        stderr: impl Into<std::process::Stdio>,
    ) -> (
        std::process::ExitStatus,
        std::time::Duration,
        std::process::Child,
    ) {
        use std::time::{Duration, Instant};
        let started = Instant::now();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", id, "--test-threads=1", "--nocapture"])
            .env(REPORT_CHILD, scenario)
            .stdin(std::process::Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .expect("premise: the test executable starts");
        let deadline = started + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("the child ran past its deadline");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        (status, started.elapsed(), child)
    }

    /// The cases set their expected wait for a stalled stream or probe independently of `PATIENCE`.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(2);

    const ROOM: std::time::Duration = std::time::Duration::from_millis(1500);

    const HOLD: std::time::Duration = std::time::Duration::from_secs(5);

    const OBSERVED: &str = "status 6: the probe ran another number of times than once for two texts; 7: the report \
                            waited outside one wait for its stalled stream or probe; 8: the list held another \
                            number of unfinished helpers than the scenario stalls; 9: the list gave another number \
                            of handles to a join than the scenario stalls; 11: a thread of the child panicked";

    const PANICKED: i32 = 11;

    /// The child reports a panic in any thread, a helper thread of `ended` included, as exit status [`PANICKED`].
    fn a_panic_ends_the_child() {
        std::panic::set_hook(Box::new(|_| std::process::exit(PANICKED)));
    }

    fn pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
        use std::os::fd::{FromRawFd as _, OwnedFd};
        let mut ends = [0; 2];
        assert_eq!(
            // SAFETY: `ends` holds room for the two descriptors `pipe2` writes.
            unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) },
            0
        );
        // SAFETY: `pipe2` succeeded, so each entry is a descriptor this case now owns.
        unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) }
    }

    fn full_pipe(waits: bool) -> (std::os::fd::OwnedFd, std::fs::File) {
        use std::os::fd::AsRawFd as _;
        let (reader, writer) = pipe();
        let mut sink = std::fs::File::from(writer);
        let fd = sink.as_raw_fd();
        // SAFETY: `sink` keeps `fd` open through each `fcntl` call.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        // SAFETY: `sink` keeps `fd` open through each `fcntl` call.
        let set = |flags: libc::c_int| unsafe { libc::fcntl(fd, libc::F_SETFL, flags) };
        assert_eq!(set(flags | libc::O_NONBLOCK), 0);
        let block = [b'x'; 4096];
        while std::io::Write::write(&mut sink, &block).is_ok() {}
        if waits {
            assert_eq!(set(flags), 0);
        }
        (reader, sink)
    }

    fn stalled(onto: &[libc::c_int]) -> std::os::fd::OwnedFd {
        use std::os::fd::AsRawFd as _;
        let (reader, sink) = full_pipe(true);
        for &descriptor in onto {
            // SAFETY: `sink` keeps its descriptor open through the `dup2` call.
            let placed = unsafe { libc::dup2(sink.as_raw_fd(), descriptor) };
            assert_eq!(
                placed, descriptor,
                "premise: the full pipe as a standard stream"
            );
        }
        reader
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the case times the report and bounds its wait for a released helper with host time"
    )]
    fn released_in_the_child() -> ! {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        static PROBED: AtomicUsize = AtomicUsize::new(0);
        let scenario = std::env::var(REPORT_CHILD).unwrap_or_default();
        let result = match scenario.as_str() {
            "failed" => Err("the release refused".to_owned()),
            _ => Ok("released".to_owned()),
        };
        let kept: &[&str] = match scenario.as_str() {
            "bare" => &[],
            _ => &KEPT,
        };
        let both = result.is_ok() && !kept.is_empty();
        let reader = match scenario.as_str() {
            "stalled output" | "kept helper" => Some(stalled(&[1])),
            "one stalled pipe" => Some(stalled(&[1, 2])),
            _ => None,
        };
        let (release, held) = std::sync::mpsc::channel::<()>();
        if scenario == "one full pipe" {
            // SAFETY: Descriptor 2 stays open through the `dup2` call.
            let placed = unsafe { libc::dup2(2, 1) };
            assert_eq!(
                placed, 1,
                "premise: standard error's pipe as standard output"
            );
        }
        let holds = scenario == "held probe";
        let probe = move || {
            PROBED.fetch_add(1, Ordering::SeqCst);
            match holds {
                true => held.recv_timeout(HOLD).is_err(),
                false => one_pipe(),
            }
        };
        let stalls = usize::from(reader.is_some() || holds || scenario == "stalled");
        a_panic_ends_the_child();
        let began = Instant::now();
        let status = ended(result, kept, probe);
        let waited = began.elapsed();
        if PROBED.load(Ordering::SeqCst) != usize::from(both) {
            std::process::exit(6)
        }
        if stalls == 1 && !(WAIT <= waited && waited < WAIT + ROOM) {
            std::process::exit(7)
        }
        if HELPERS.unfinished() != stalls {
            std::process::exit(8)
        }
        if matches!(scenario.as_str(), "kept helper" | "held probe") {
            drop((release, reader));
            let deadline = Instant::now() + Duration::from_secs(10);
            while HELPERS.unfinished() != 0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut joined = 0;
            HELPERS.join_finished(|outcome| {
                joined += 1;
                kept_threads::forget_payload(outcome);
            });
            if joined != stalls {
                std::process::exit(9)
            }
        }
        std::process::exit(i32::from(status))
    }

    #[test]
    fn each_kept_entry_gets_its_line_on_a_working_standard_error_and_a_failure_its_own() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("kestrike-bind-lines-{}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .expect("premise: a fresh directory of this case");
        let id = "tests::each_kept_entry_gets_its_line_on_a_working_standard_error_and_a_failure_its_own";
        let mut seen = Vec::new();
        for scenario in ["released", "failed"] {
            let path = dir.join(scenario);
            let sink = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            let (status, stdout) = child(id, scenario, sink);
            let lines = std::fs::read_to_string(&path).unwrap();
            seen.push((status.code(), stdout.contains("released\n"), lines));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let kept = KEPT_LINES;
        assert_eq!(
            seen,
            [
                (Some(0), true, kept.to_owned()),
                (
                    Some(1),
                    false,
                    format!("{kept}kestrike-bind: the release refused\n")
                ),
            ],
            "(the status, the verdict, standard error's lines)"
        );
    }

    #[test]
    fn a_kept_staging_entry_s_line_names_its_directory_and_the_runbook_step() {
        if let Some(dir) = std::env::var_os(REPORT_CHILD) {
            let binder = Binder {
                host: Host::system(),
                kernel: SysfsKernel,
                state_dir: PathBuf::from(&dir),
            };
            let (released, kept) = binder.release_kept(&[]);
            let result = released.map(|()| "released".to_owned());
            std::process::exit(i32::from(ended(
                result,
                located(&kept, Path::new(&dir)),
                one_pipe,
            )))
        }
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("kestrike-bind-kept-{}", std::process::id()));
        let state = dir.join("state");
        for made in [&dir, &state] {
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(made)
                .expect("premise: a fresh directory of this case");
        }
        std::fs::write(state.join("mappings.tmp"), b"format=4\ninstance=cut").unwrap();
        let path = dir.join("stderr");
        let sink = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let id = "tests::a_kept_staging_entry_s_line_names_its_directory_and_the_runbook_step";
        let (status, stdout) = child(id, state.to_str().unwrap(), sink);
        let lines = std::fs::read_to_string(&path).unwrap();
        let staged = std::fs::read(state.join("mappings.tmp"));
        std::fs::remove_dir_all(&dir).unwrap();
        let kept = format!(
            "kestrike-bind: owner lock: kept the staging entry \"mappings.tmp\" in {}: bytes its record's \
             proof refuses; see RB-bind-volume step 3\n",
            state.display()
        );
        assert_eq!(status.code(), Some(1), "{status}: {stdout}{lines}");
        assert_eq!(
            lines.lines().next().map(|line| format!("{line}\n")),
            Some(kept)
        );
        assert_eq!(staged.ok().as_deref(), Some(&b"format=4\ninstance=cut"[..]));
    }

    /// Writes to `/dev/full` fail with `ENOSPC`, so `ended` meets a failed standard-error write in the child.
    #[test]
    fn a_kept_line_that_standard_error_refuses_leaves_the_verdict_and_the_exit_status() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("premise: /dev/full opens");
        let id =
            "tests::a_kept_line_that_standard_error_refuses_leaves_the_verdict_and_the_exit_status";
        let (status, stdout) = child(id, "full", full);
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {stdout}");
        assert!(
            stdout.contains("released\n"),
            "the verdict line follows the refused kept lines: {stdout}"
        );
    }

    fn reported_onto_a_refusing_stream(scenario: &str) -> ! {
        use std::os::fd::{AsFd as _, AsRawFd as _};
        let (stream, sink) = scenario
            .split_once(" on ")
            .expect("premise: a stream and a sink");
        let (sink, errno) = match sink {
            "/dev/full" => {
                let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
                (full.expect("premise: /dev/full opens"), libc::ENOSPC)
            }
            "a closed pipe" => {
                let (reader, writer) = pipe();
                drop(reader);
                (std::fs::File::from(writer), libc::EPIPE)
            }
            other => panic!("premise: a sink of this case: {other:?}"),
        };
        let (descriptor, result) = match stream {
            "output" => (1, Ok("released".to_owned())),
            "errors" => (2, Err("the release refused".to_owned())),
            other => panic!("premise: a stream of this case: {other:?}"),
        };
        // SAFETY: `sink` keeps its descriptor open through the `dup2` call.
        let placed = unsafe { libc::dup2(sink.as_raw_fd(), descriptor) };
        assert_eq!(placed, descriptor, "premise: the sink as a standard stream");
        let standard = match stream {
            "output" => std::io::stdout().as_fd().try_clone_to_owned(),
            _ => std::io::stderr().as_fd().try_clone_to_owned(),
        };
        let standard = standard.expect("premise: a duplicate of the standard stream");
        let refused = std::io::Write::write(&mut std::fs::File::from(standard), b"x");
        let refused = refused.expect_err("premise: the standard stream refuses a write");
        assert_eq!(refused.raw_os_error(), Some(errno), "premise: {scenario}");
        a_panic_ends_the_child();
        std::process::exit(i32::from(ended(result, [""; 0], one_pipe)))
    }

    #[test]
    fn a_stream_that_refuses_every_write_leaves_the_exit_status_of_the_bind_or_release() {
        if let Ok(scenario) = std::env::var(REPORT_CHILD) {
            reported_onto_a_refusing_stream(&scenario);
        }
        let id = "tests::a_stream_that_refuses_every_write_leaves_the_exit_status_of_the_bind_or_release";
        let seen = [
            "output on /dev/full",
            "output on a closed pipe",
            "errors on /dev/full",
            "errors on a closed pipe",
        ]
        .map(|scenario| {
            let (reader, writer) = pipe();
            let (status, _, _) = child_onto(id, scenario, std::process::Stdio::null(), writer);
            let mut errors = String::new();
            std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut errors).unwrap();
            (
                status.code(),
                scenario.starts_with("output") && !errors.is_empty(),
            )
        });
        assert_eq!(
            seen,
            [
                (Some(0), false),
                (Some(0), false),
                (Some(1), false),
                (Some(1), false)
            ],
            "(the status, a line on the standard error of a completed release): a completed release over each \
             refusing standard output, a refused one over each refusing standard error; status {PANICKED} is a \
             child whose thread panicked"
        );
    }

    /// With `SIGXFSZ` at its default disposition and unblocked, a write to a regular file at the process's soft file
    /// size limit ends the process by the signal.
    #[test]
    fn a_kept_line_past_the_file_size_limit_leaves_the_verdict_and_the_exit_status() {
        const LIMIT: u64 = 4096;
        if std::env::var_os(REPORT_CHILD).is_some() {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            let signal = {
                // SAFETY: `sigemptyset` initializes the zeroed set before `sigaddset` reads it.
                let mut set = unsafe { std::mem::zeroed::<libc::sigset_t>() };
                // SAFETY: `set` is a writable signal set.
                unsafe {
                    libc::sigemptyset(&mut set);
                    libc::sigaddset(&mut set, libc::SIGXFSZ);
                }
                set
            };
            // SAFETY: `limit` is an initialized `rlimit` and `signal` an initialized set; each call changes the
            // calling process's or thread's own state.
            let ready = unsafe {
                let inherited = libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) == 0;
                limit.rlim_cur = LIMIT.min(limit.rlim_max);
                inherited
                    && libc::setrlimit(libc::RLIMIT_FSIZE, &limit) == 0
                    && libc::signal(libc::SIGXFSZ, libc::SIG_DFL) != libc::SIG_ERR
                    && libc::pthread_sigmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) == 0
            };
            assert!(
                ready,
                "premise: the child lowers its soft limit under the hard limit it inherited and leaves SIGXFSZ at \
                 its default"
            );
            released_in_the_child();
        }
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("kestrike-bind-limit-{}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .expect("premise: a fresh directory of this case");
        let path = dir.join("stderr");
        std::fs::write(&path, vec![b'x'; LIMIT as usize]).unwrap();
        let at_limit = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let id =
            "tests::a_kept_line_past_the_file_size_limit_leaves_the_verdict_and_the_exit_status";
        let (status, stdout) = child(id, "limit", at_limit);
        let length = std::fs::metadata(&path).unwrap().len();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {stdout}");
        assert!(stdout.contains("released\n"), "{stdout}");
        assert_eq!(length, LIMIT, "the file at its limit took no byte");
    }

    /// Keeping `reader` open and idle makes a blocking write to the full pipe wait for space.
    #[test]
    fn a_stalled_standard_error_leaves_the_verdict_and_the_exit_status_within_the_patience() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let (reader, sink) = full_pipe(true);
        let id = "tests::a_stalled_standard_error_leaves_the_verdict_and_the_exit_status_within_the_patience";
        let piped = std::process::Stdio::piped();
        let (status, elapsed, mut child) = child_onto(id, "stalled", piped, sink);
        drop(reader);
        let mut stdout = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut stdout).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {stdout}");
        assert!(stdout.contains("released\n"), "{stdout}");
        assert!(
            WAIT <= elapsed,
            "the child ran {elapsed:?}, under the one wait its stalled stream costs"
        );
    }

    #[test]
    fn a_stalled_standard_output_leaves_the_kept_lines_and_the_exit_status_within_the_patience() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let (reader, writer) = pipe();
        let id = "tests::a_stalled_standard_output_leaves_the_kept_lines_and_the_exit_status_within_the_patience";
        let null = std::process::Stdio::null();
        let (status, elapsed, _) = child_onto(id, "stalled output", null, writer);
        let mut lines = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut lines).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {lines}");
        assert_eq!(lines, KEPT_LINES);
        assert!(
            WAIT <= elapsed,
            "the child ran {elapsed:?}, under the one wait its stalled stream costs"
        );
    }

    #[test]
    fn a_helper_that_outlasts_the_patience_leaves_its_handle_in_the_list_for_a_later_join() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::a_helper_that_outlasts_the_patience_leaves_its_handle_in_the_list_for_a_later_join";
        let null = std::process::Stdio::null;
        let (status, _, _) = child_onto(id, "kept helper", null(), null());
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}");
    }

    #[test]
    fn one_stalled_pipe_for_both_streams_costs_one_wait_and_one_helper() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::one_stalled_pipe_for_both_streams_costs_one_wait_and_one_helper";
        let null = std::process::Stdio::null;
        let (status, _, _) = child_onto(id, "one stalled pipe", null(), null());
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}");
    }

    #[test]
    fn a_report_of_one_text_runs_no_probe_and_a_report_of_two_texts_runs_one() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::a_report_of_one_text_runs_no_probe_and_a_report_of_two_texts_runs_one";
        let seen = ["failed", "bare", "released"]
            .map(|scenario| child(id, scenario, std::process::Stdio::null()).0.code());
        assert_eq!(seen, [Some(1), Some(0), Some(0)], "{OBSERVED}");
    }

    fn one_file(id: &str, scenario: &str) -> (std::process::ExitStatus, String) {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let name = scenario.replace(' ', "-");
        let dir = base.join(format!("kestrike-bind-{name}-{}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .expect("premise: a fresh directory of this case");
        let path = dir.join("both");
        let both = std::fs::OpenOptions::new()
            .append(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let second = both.try_clone().unwrap();
        let (status, _, _) = child_onto(id, scenario, both, second);
        let seen = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        (status, seen)
    }

    #[test]
    fn one_file_for_both_streams_takes_the_kept_lines_ahead_of_the_verdict() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::one_file_for_both_streams_takes_the_kept_lines_ahead_of_the_verdict";
        let (status, seen) = one_file(id, "one file");
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {seen}");
        assert!(
            seen.ends_with(&format!("{KEPT_LINES}released\n")),
            "{seen:?}"
        );
    }

    #[test]
    fn a_probe_that_outlasts_the_patience_leaves_both_texts_once_in_the_lines_first_order() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let id = "tests::a_probe_that_outlasts_the_patience_leaves_both_texts_once_in_the_lines_first_order";
        let (status, seen) = one_file(id, "held probe");
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {seen}");
        assert!(
            seen.ends_with(&format!("{KEPT_LINES}released\n")),
            "{seen:?}"
        );
        assert_eq!(seen.matches("released\n").count(), 1, "{seen:?}");
    }

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "the case drains the pipe from a thread of its own, half a second of host time behind the child's start"
    )]
    fn one_full_pipe_that_refuses_a_waiting_write_takes_both_texts_once_it_drains() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let (reader, sink) = full_pipe(false);
        let (started, output) = pipe();
        let drained = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let begun = std::io::Read::read_to_end(&mut std::fs::File::from(started), &mut bytes);
            std::thread::sleep(std::time::Duration::from_millis(500));
            bytes.clear();
            let emptied = std::io::Read::read_to_end(&mut std::fs::File::from(reader), &mut bytes);
            begun.and(emptied).map(|_| bytes)
        });
        let id =
            "tests::one_full_pipe_that_refuses_a_waiting_write_takes_both_texts_once_it_drains";
        let (status, _, _) = child_onto(id, "one full pipe", output, sink);
        let bytes = drained.join().unwrap().unwrap();
        let seen = String::from_utf8(bytes).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}");
        assert!(
            seen.starts_with('x'),
            "premise: the pipe was full: {seen:?}"
        );
        assert_eq!(
            seen.trim_start_matches('x'),
            format!("released\n{KEPT_LINES}")
        );
    }

    #[test]
    fn one_pipe_for_both_streams_takes_the_verdict_ahead_of_the_kept_lines() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            released_in_the_child();
        }
        let (reader, writer) = pipe();
        let second = writer.try_clone().unwrap();
        let id = "tests::one_pipe_for_both_streams_takes_the_verdict_ahead_of_the_kept_lines";
        let (status, _, child) = child_onto(id, "one pipe", writer, second);
        drop(child);
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut seen).unwrap();
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {seen}");
        let kept = KEPT_LINES;
        let places = (seen.find("released\n"), seen.find(kept));
        assert!(
            matches!(places, (Some(verdict), Some(lines)) if verdict < lines),
            "(the verdict's place, the kept lines' place) = {places:?} in {seen:?}"
        );
    }

    const TERMINAL: &str = "tests::a_kept_line_onto_a_terminal_from_a_background_group_leaves_the_verdict_and_the_exit_status";

    #[derive(Debug, PartialEq, Eq)]
    enum Reaped {
        Ended,
        Lost,
        Wait,
        Killed(i32),
    }

    fn reaped(waited: libc::pid_t, writer: libc::pid_t, stopped: bool, overdue: bool) -> Reaped {
        match waited {
            failed if failed < 0 => Reaped::Lost,
            ended if ended == writer && !stopped => Reaped::Ended,
            held if held == writer => Reaped::Killed(3),
            _ if overdue => Reaped::Killed(5),
            _ => Reaped::Wait,
        }
    }

    #[test]
    fn the_terminal_case_s_supervisor_signals_its_writer_only_behind_a_wait_that_left_it_unreaped()
    {
        let writer = 7;
        let seen = [
            (-1, false, false),
            (-1, false, true),
            (writer, false, false),
            (writer, true, false),
            (0, false, false),
            (0, false, true),
        ]
        .map(|(waited, stopped, overdue)| reaped(waited, writer, stopped, overdue));
        assert_eq!(
            seen,
            [
                Reaped::Lost,
                Reaped::Lost,
                Reaped::Ended,
                Reaped::Killed(3),
                Reaped::Wait,
                Reaped::Killed(5),
            ],
            "a failed wait, a failed wait past the deadline, an exit, a stop, a running writer, and one past \
             the deadline"
        );
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the case bounds its waits for the writer and for the terminal's bytes with host time"
    )]
    fn released_from_a_background_group_of_a_terminal() -> ! {
        use std::os::fd::{FromRawFd as _, OwnedFd};
        use std::os::unix::process::CommandExt as _;
        use std::time::{Duration, Instant};
        let mut name = [0 as libc::c_char; 64];
        // SAFETY: `ptsname_r` requires `name` to be writable for the supplied length. On success, `name` contains a
        // NUL-terminated path. `modes` is a writable `termios`.
        let (master, terminal) = unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            let ready = libc::setsid() != -1
                && master >= 0
                && libc::grantpt(master) == 0
                && libc::unlockpt(master) == 0
                && libc::ptsname_r(master, name.as_mut_ptr(), name.len()) == 0
                && libc::fcntl(master, libc::F_SETFL, libc::O_NONBLOCK) == 0;
            assert!(ready, "premise: a session of its own and a pseudoterminal");
            let terminal = libc::open(name.as_ptr(), libc::O_RDWR);
            let mut modes = std::mem::zeroed::<libc::termios>();
            let stops = terminal >= 0 && libc::tcgetattr(terminal, &mut modes) == 0 && {
                modes.c_lflag |= libc::TOSTOP;
                libc::tcsetattr(terminal, libc::TCSANOW, &modes) == 0
            };
            assert!(
                stops && libc::tcgetpgrp(terminal) == libc::getpgrp(),
                "premise: the pseudoterminal is the session's controlling terminal and stops background writers"
            );
            (master, terminal)
        };
        // SAFETY: `posix_openpt` and `open` succeeded, so each is a descriptor this case now owns.
        let (master, terminal) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(terminal)) };
        let mut master = std::fs::File::from(master);
        let onto = terminal
            .try_clone()
            .expect("premise: a second descriptor of the terminal");
        let writer = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TERMINAL, "--test-threads=1", "--nocapture"])
            .env(REPORT_CHILD, "terminal writer")
            .process_group(0)
            .stdin(std::process::Stdio::null())
            .stderr(onto)
            .spawn()
            .expect("premise: the test executable starts");
        let writer = libc::pid_t::try_from(writer.id()).expect("premise: a process ID in range");
        let deadline = Instant::now() + Duration::from_secs(30);
        let state = loop {
            let mut state = 0;
            // SAFETY: `state` is a writable `c_int` that outlives the call.
            let waited =
                unsafe { libc::waitpid(writer, &mut state, libc::WUNTRACED | libc::WNOHANG) };
            let stopped = waited == writer && libc::WIFSTOPPED(state);
            let status = match reaped(waited, writer, stopped, Instant::now() >= deadline) {
                Reaped::Ended => break state,
                Reaped::Lost => std::process::exit(5),
                Reaped::Wait => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Reaped::Killed(status) => status,
            };
            // SAFETY: `writer` holds the spawned child's PID, and `state` is a writable `c_int` that outlives the
            // call.
            unsafe {
                libc::kill(writer, libc::SIGKILL);
                libc::waitpid(writer, &mut state, 0);
            }
            std::process::exit(status)
        };
        if !libc::WIFEXITED(state) {
            std::process::exit(5)
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        let shown = loop {
            let mut part = [0; 4096];
            if let Ok(taken) = std::io::Read::read(&mut master, &mut part) {
                seen.extend_from_slice(&part[..taken]);
            }
            if String::from_utf8_lossy(&seen).replace("\r\n", "\n") == KEPT_LINES {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        drop(terminal);
        if libc::WEXITSTATUS(state) == 0 && !shown {
            std::process::exit(10)
        }
        std::process::exit(libc::WEXITSTATUS(state))
    }

    fn released_with_the_terminal_s_stop_armed() -> ! {
        // SAFETY: `sigemptyset` initializes the signal set before `sigaddset` reads it.
        let armed = unsafe {
            let mut set = std::mem::zeroed::<libc::sigset_t>();
            libc::sigemptyset(&mut set) == 0
                && libc::sigaddset(&mut set, libc::SIGTTOU) == 0
                && libc::signal(libc::SIGTTOU, libc::SIG_DFL) != libc::SIG_ERR
                && libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) == 0
        };
        if !armed {
            std::process::exit(4)
        }
        released_in_the_child()
    }

    #[test]
    fn a_kept_line_onto_a_terminal_from_a_background_group_leaves_the_verdict_and_the_exit_status()
    {
        match std::env::var(REPORT_CHILD).as_deref() {
            Ok("terminal writer") => released_with_the_terminal_s_stop_armed(),
            Ok(_) => released_from_a_background_group_of_a_terminal(),
            Err(_) => {}
        }
        let (status, stdout) = child(TERMINAL, "terminal", std::process::Stdio::null());
        assert_eq!(
            status.code(),
            Some(0),
            "status 3 is a writer that SIGTTOU stopped, 4 one that could not arm the stop, 5 one that a signal \
             ended or that ran past its bound, 10 a terminal that shows other bytes than the kept lines; \
             {OBSERVED}: {status}: {stdout}"
        );
        assert!(stdout.contains("released\n"), "{stdout}");
    }
}
