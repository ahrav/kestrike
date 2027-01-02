//! `kestrike-bind` binds the configured volume's NVMe controller, the
//! dataplane ENI, or both to `vfio-pci` for Kestrike, or releases them back
//! to their kernel drivers. `crates/kestrike/help/kestrike-bind.md` lists
//! usage and requirements for binding and release.
//!
//! Argument parsing precedes the privilege check.
//!
//! A failed diagnostic or
//! verdict write preserves the exit status.
//!
//! `format-set`, as the first argument alone, prints the format set this build declares under the SHA-256 of
//! the regular file at `/proc/self/exe`, which on the kernel's own `/proc` is the file the kernel started, this
//! program's own executable where the program is started by its path, in the
//! form `kestrike-inspect format-set` prints its own
//! (`kestrike::failover::rollout::print::word`), and exits 0, or 2 with no set where the executable could not be
//! read and 2 where the set could not be written. It needs no privilege, reads no state directory and changes
//! nothing; a word behind it is a usage refusal, with status 2, except `--version` and `-V`, which answer the
//! version.
//!
#![doc = include_str!("../../help/kestrike-bind.md")]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kestrike::bind::{
    BindError, BindRequest, Binder, BootMarkRefusal, CROSSING, DEVICE_LOCKS, DeviceKind,
    DeviceRequest, ESCALATE, EarlierBoot, EarlierRecord, EniClass, EniClasses, EniError,
    EniRequest, Host, IdentityError, Imds, KEPT_ACT, KeptStaging, KernelFault, LOCK_NAME, Left,
    MANIFEST_BYTES, ManifestStep, Mappings, MappingsError, ModuleLine, NOT_THE_WRITER, OtherRecord,
    PathFault, Rebound, RecordIdentity, Released, RootRule, SESSION_SPAN, StateDirFault,
    StateDirRefusal, SysfsKernel, Unmoved, Unruled, Unshown, VFIO_MODULES, VfioPosture, WcError,
    WcManifest, admit_state_dir, drive_above, escaped_path, identities, is_cache_volume, is_eni_id,
    is_serial, is_volume_id, make_state_dir, mappings_path, move_kept, one_station, serial_of,
    shell_word,
};
use kestrike::failover::rollout::Family;
use kestrike::host::{config::Config, owners_fit::fits, plan::recovery_cpus};
use kestrike::net::MAX_PEERS;
use kestrike::version::{self, Access, Format};

/// `TOKEN_TTL` specifies the metadata token lifetime in seconds. A session of that lifetime lasts at least
/// `SESSION_SPAN` of the binder, the span past the kernel's clock that a bind with an ENI has its session
/// cover ahead of its first driver write: the assertion below holds the lifetime to that span.
const TOKEN_TTL: u32 = 3600;

const _: () = assert!(TOKEN_TTL as u64 >= SESSION_SPAN.as_secs());

/// The usage and requirements `--help` prints.
const HELP: &str = include_str!("../../help/kestrike-bind.md");

const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

const FORMATS: [Format; 1] = [Format::Family(Family::Mappings, Access::Both)];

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
    /// The volume a bind binds, or the volume a release expects its record to name.
    volume: Option<String>,
    /// The identity of the record that a release was licensed for.
    identity: Option<Box<RecordIdentity>>,
    detached: bool,
    kind: Option<DeviceKind>,
    serial: Option<String>,
    eni: Option<String>,
    peers: Vec<Ipv4Addr>,
    allow_no_iommu: bool,
    earlier_boot: bool,
    owner_file: Option<PathBuf>,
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
        "kestrike-bind: {message}; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu] [--earlier-boot] [--owner-file <file>]; or --release [--volume <id> [--detached] | --record <identity>]; or --move-kept with --state-dir <dir>; and optionally --state-dir <dir> and --other-state-dir <dir>...; --help prints the usage and requirements"
    );
    ExitCode::from(USAGE)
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

    fn joined(parts: Vec<(String, String)>) -> Option<Self> {
        let (causes, remedies): (Vec<String>, Vec<String>) = parts.into_iter().unzip();
        (!causes.is_empty()).then(|| Self {
            cause: causes.join("; "),
            remedy: remedies.join("; "),
        })
    }

    fn lines(&self) -> [String; 2] {
        [
            format!("kestrike-bind: cause: {}", printable(&self.cause)),
            format!("kestrike-bind: remedy: {}", printable(&self.remedy)),
        ]
    }
}

fn printable(text: &str) -> String {
    text.chars()
        .map(|c| match c.is_control() {
            true => c.escape_default().to_string(),
            false => c.to_string(),
        })
        .collect()
}

fn explain(slip: Option<Slip>) {
    for line in slip.iter().flat_map(Slip::lines) {
        eprintln!("{line}");
    }
}

struct Refusal<'e> {
    error: &'e BindError,
    slip: Option<Slip>,
}

impl std::fmt::Display for Refusal<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.error)?;
        for line in self.slip.iter().flat_map(Slip::lines) {
            write!(f, "\n{line}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
struct Given {
    release: bool,
    move_kept: bool,
    state_dir: bool,
    others: bool,
    volume: bool,
    record: bool,
    eni: bool,
    peers: bool,
    manifest: bool,
    allow_no_iommu: bool,
    earlier_boot: bool,
    kind: bool,
    serial: bool,
    detached: bool,
    owner_file: bool,
}

fn choose_one(given: &Given) -> Option<Slip> {
    let mut parts = Vec::new();
    if given.move_kept {
        let other = [
            (given.release, "--release"),
            (given.volume, "--volume"),
            (given.record, "--record"),
            (given.eni, "--eni"),
            (given.peers, "--peer"),
            (given.manifest, "--wc-manifest"),
            (given.allow_no_iommu, "--allow-no-iommu"),
            (given.earlier_boot, "--earlier-boot"),
            (given.kind, "--kind"),
            (given.serial, "--serial"),
            (given.others, "--other-state-dir"),
            (given.detached, "--detached"),
            (given.owner_file, "--owner-file"),
        ];
        let named: Vec<&str> = (other.iter())
            .filter(|(on, _)| *on)
            .map(|(_, name)| *name)
            .collect();
        if !named.is_empty() {
            let named = named.join(", ");
            parts.push((
                format!("--move-kept came with {named}, which a bind or a release takes"),
                match given.record {
                    true => "give --release in the place of --move-kept".to_owned(),
                    false => format!("drop {named} from the move, or drop --move-kept"),
                },
            ));
        }
        if !given.state_dir {
            parts.push((
                "--move-kept came with no --state-dir".to_owned(),
                "give --state-dir the state directory whose staging entries the run moves aside"
                    .to_owned(),
            ));
        }
    } else if given.release {
        let bind = [
            (given.eni, "--eni"),
            (given.peers, "--peer"),
            (given.manifest, "--wc-manifest"),
            (given.allow_no_iommu, "--allow-no-iommu"),
            (given.earlier_boot, "--earlier-boot"),
            (given.kind, "--kind"),
            (given.serial, "--serial"),
            (given.owner_file, "--owner-file"),
        ];
        let named: Vec<&str> = (bind.iter())
            .filter(|(on, _)| *on)
            .map(|(_, name)| *name)
            .collect();
        if !named.is_empty() {
            let options = match named.len() {
                1 => "an option of a bind",
                _ => "options of a bind",
            };
            let named = named.join(", ");
            let bind = match (given.record, given.detached) {
                (true, _) => "",
                (false, true) => ", or drop --release and --detached to bind",
                (false, false) => ", or drop --release to bind",
            };
            parts.push((
                format!("--release came with {named}, {options}"),
                format!("drop {named} from the release{bind}"),
            ));
        }
        if given.record && (given.volume || given.detached) {
            parts.push((
                "--record came with --volume or --detached".to_owned(),
                DETACHED_RELEASE.to_owned(),
            ));
        } else if given.detached && !given.volume {
            parts.push((
                "--detached came with no --volume".to_owned(),
                "give --volume the ID of the detached volume, or drop --detached".to_owned(),
            ));
        }
    } else if given.record {
        parts.push((
            "--record came with no --release".to_owned(),
            "give --release".to_owned(),
        ));
    } else {
        if given.detached {
            parts.push((
                "--detached came with no --release".to_owned(),
                "give --detached with --release --volume <id> alone, or drop --detached".to_owned(),
            ));
        }
        if !given.volume && !given.eni {
            parts.push((
                "the command gives none of --release, --volume and --eni".to_owned(),
                "give --release, or --wc-manifest <file> with --volume <id>, --eni <id> --peer <ipv4>..., or both"
                    .to_owned(),
            ));
        }
        if given.eni && !given.peers {
            parts.push((
                "--eni came with no --peer".to_owned(),
                "give --peer <ipv4> for each peer the ENI reaches".to_owned(),
            ));
        }
        if given.peers && !given.eni {
            parts.push((
                "--peer came with no --eni".to_owned(),
                "give the --eni that reaches the peers, or drop --peer".to_owned(),
            ));
        }
        if given.owner_file && !given.eni {
            parts.push((
                "--owner-file came with no --eni".to_owned(),
                "give the --eni of one owner of a shared drive, or drop --owner-file".to_owned(),
            ));
        }
    }
    Slip::joined(parts)
}

const FRESH: &str = "name a --state-dir that root alone owns and can write, and of mode 0700 where it exists, which the tool creates with mode 0700 where it is absent; for a volume that an owner attaches, name one outside /run and /var/run, as kestrike-bind --help states";

const HELD: &str = "give --state-dir the directory that holds this binding's record, where that is another one; where it is this one, escalate with this output to the owner of the host's bindings, and change no entry on the way to it";

const UNREAD: &str = "where this is the state directory of this volume, escalate with this output to the owner of the host's bindings, and name no other directory in its place: its record and its lock were not read; where another directory was meant, give that one";

const BOUND_BEFORE: &str = "where a bind of this volume was ever started with this state directory, whatever it printed, change nothing and escalate with this output to the owner of the host's bindings; otherwise ";

fn state_dir_slip(state_dir: &Path, release: bool, error: &io::Error) -> Option<Slip> {
    let named = match release {
        true => HELD,
        false => FRESH,
    };
    let ruled = match release {
        true => HELD.to_owned(),
        false => format!("{BOUND_BEFORE}{FRESH}"),
    };
    let refusal = StateDirRefusal::of(error)?;
    let (path, dir) = (escaped_path(refusal.path()), escaped_path(state_dir));
    let (at, above) = match refusal.path() == state_dir {
        true => (
            format!("the state directory {dir}"),
            format!("the state directory {dir}"),
        ),
        false => (
            format!("{path}, on the way to the state directory {dir},"),
            format!("{path}, on the way to the state directory {dir}"),
        ),
    };
    let planted = |by: &str| {
        format!(
            "{ruled}; {path} can hold entries {by} placed, which a bind or a release there would read"
        )
    };
    let resolved = match release {
        true => {
            "name the directory that holds this binding's record by an absolute path whose links \
             all resolve; where no such path reaches it, escalate with this output to the owner \
             of the host's bindings, and change no entry on the way to it"
        }
        false => "name the --state-dir by an absolute path whose links all resolve",
    };
    let unresolved = format!("the path of the state directory {dir} does not resolve at {path}");
    let unread = |released: &'static str| match release {
        true => released,
        false => UNREAD,
    };
    match refusal.fault() {
        StateDirFault::Untrusted(PathFault::Owner(uid)) => Slip::of(
            format!("{at} is owned by user {uid}, and the tool admits root alone"),
            planted(&format!("user {uid}")),
        ),
        StateDirFault::Untrusted(PathFault::Overflow(uid)) => Slip::of(
            format!(
                "{at} reads as owned by user {uid}, the overflow user ID, which the kernel reports \
                 for an owner outside this user namespace's mapping and for an account that holds \
                 that ID"
            ),
            format!("run kestrike-bind as root of the host's own user namespace, or {ruled}"),
        ),
        StateDirFault::Untrusted(PathFault::Writable(mode)) => Slip::of(
            format!("{at} grants its group or other users write permission (mode {mode:04o})"),
            planted("another user"),
        ),
        StateDirFault::Untrusted(PathFault::FileSystem(kind)) => {
            Slip::of(refused_type(&at, *kind), ruled)
        }
        StateDirFault::Unexamined(PathFault::Unread, made) | StateDirFault::Create(made)
            if made.kind() == io::ErrorKind::NotADirectory =>
        {
            Slip::of(
                format!(
                    "an entry above {above}, or that entry named with a trailing separator, is \
                     no directory"
                ),
                named,
            )
        }
        StateDirFault::Unexamined(PathFault::Unresolved, error) => Slip::of(
            format!(
                "{unresolved}: the read of its canonical form, of the current directory or of a \
                 link's target answered {error}"
            ),
            match error.kind() {
                io::ErrorKind::NotFound => resolved,
                _ => unread(resolved),
            },
        ),
        StateDirFault::Unexamined(_, error) => Slip::of(
            format!("{at} could not be opened, or its file system type or metadata read: {error}"),
            unread(named),
        ),
        StateDirFault::Untrusted(PathFault::Unresolved) => Slip::of(unresolved, resolved),
        StateDirFault::Create(made) if made.kind() == io::ErrorKind::AlreadyExists => {
            Slip::of(format!("{at} exists and is no directory"), named)
        }
        StateDirFault::Untrusted(PathFault::Proc | PathFault::Unread)
        | StateDirFault::Create(_) => None,
    }
}

fn refused_type(at: &str, kind: i64) -> String {
    format!(
        "{at} stands on a file system of type {kind:#x}, and the tool admits tmpfs, ext2/3/4, XFS, \
         Btrfs, F2FS, bcachefs and overlayfs alone"
    )
}

fn other_state_dir_slip(refusal: &StateDirRefusal) -> Option<Slip> {
    let at = format!("the --other-state-dir {}", escaped_path(refusal.path()));
    let given =
        "give each --other-state-dir another owner's state directory; where this directory is one,";
    let unread = format!(
        "{given} escalate with this output to the owner of the host's bindings, and change no \
         entry at it: its record was not read"
    );
    let unowned = format!(
        "{given} change neither its owner nor its mode and no entry at it, since a changed mode \
         shows nothing of who wrote there, make no bind and no release beside it, and escalate \
         with this output and that of ls -lan of the directory to the owner of the host's \
         bindings: its record was not read"
    );
    let user = "the tool takes another owner's record as that owner's word on its devices, and \
                its user is the directory's owner";
    let held = |fault: String| match refusal.held() {
        Some((owner, mode)) => format!("{at} is user {owner}'s, with mode {mode:04o}"),
        None => format!("{at} {fault}"),
    };
    match refusal.fault() {
        StateDirFault::Untrusted(PathFault::FileSystem(kind)) => {
            Slip::of(refused_type(&at, *kind), unread)
        }
        StateDirFault::Unexamined(PathFault::Unread, error) => Slip::of(
            format!("the file system type of {at} was not read: {error}"),
            unread,
        ),
        StateDirFault::Untrusted(PathFault::Writable(mode)) => Slip::of(
            format!(
                "{}, so its group or other users can write it: {user}, so a record in a \
                 directory that another user can write is no such word",
                held(format!("reads mode {mode:04o}"))
            ),
            unowned,
        ),
        StateDirFault::Untrusted(PathFault::Overflow(owner)) => Slip::of(
            format!(
                "{}, and that user is the kernel's overflow user ID, which each user outside \
                 this user namespace's mapping shows: {user}",
                held(format!("is user {owner}'s"))
            ),
            unowned,
        ),
        _ => None,
    }
}

fn unruled_slip(unruled: &Unruled, arguments: &Arguments) -> Option<Slip> {
    let Unruled { path, owner, mode } = unruled;
    let file = escaped_path(path);
    let held = format!("is user {owner}'s, with mode {mode:04o}");
    let reads = "change neither its owner nor its mode and edit no line of it, since a changed \
                 mode shows nothing of who wrote it; read its owner, its mode and its times with \
                 stat, and";
    if *path == mappings_path(&arguments.state_dir) {
        return Slip::of(
            format!(
                "the record {file} {held}: a release restores each driver, address and route \
                 from its record, and a bind with --earlier-boot binds over it, only where root \
                 or the state directory's owner owns the file and neither its group nor other \
                 users can write it; the tool wrote no driver file, changed no address and no \
                 route, and left the record as it stands"
            ),
            format!(
                "leave the record in place, {reads} {ESCALATE} with that read; make no release \
                 from this record with this build or with another"
            ),
        );
    }
    Slip::of(
        format!(
            "the mappings record {file} of an --other-state-dir {held}: the tool takes another \
             owner's record as that owner's word on its devices only where root or that \
             directory's owner owns the file and neither its group nor other users can write \
             it; the tool read no device as free or as held from it, wrote no driver file, \
             changed no address and no route, and changed no record"
        ),
        format!(
            "leave that record in place, {reads} {ESCALATE} with that read; make no bind and \
             no release beside that record, and keep every --other-state-dir of this command"
        ),
    )
}

fn escaped(path: &Path) -> String {
    format!("\"{}\"", escaped_path(path))
}

fn state_dir_refused(arguments: &Arguments, error: &io::Error) -> Option<Slip> {
    state_dir_slip(&arguments.state_dir, arguments.reads_record(), error)
}

fn state_dir_ready(arguments: &Arguments, owner: u32) -> Result<(), (String, Option<Slip>)> {
    let state_dir = arguments.state_dir.as_path();
    let release = matches!(arguments.action, Action::Release);
    let ready = match release {
        true => admit_state_dir(state_dir, owner),
        false => make_state_dir(state_dir, owner),
    };
    ready.map_err(|error| {
        let refused = StateDirRefusal::of(&error);
        let unreached = match refused.map(StateDirRefusal::fault) {
            Some(StateDirFault::Untrusted(PathFault::Unread | PathFault::Unresolved)) => true,
            Some(StateDirFault::Unexamined(PathFault::Unread | PathFault::Unresolved, cause)) => {
                cause.kind() == io::ErrorKind::NotFound
            }
            _ => false,
        };
        let absent = |path: &Path| {
            unreached
                && matches!(std::fs::metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
        };
        let above = match state_dir.parent() {
            Some(above) if above.as_os_str().is_empty() => Path::new("."),
            Some(above) => above,
            None => state_dir,
        };
        let named = escaped(state_dir);
        if release && absent(state_dir) {
            return (
                format!("the state directory {named} does not stand, and a release makes none"),
                Slip::of(
                    format!(
                        "no entry stands at {named}, or the entry there is a link that leads to none"
                    ),
                    HELD,
                ),
            );
        }
        if !release && absent(above) {
            let parent = escaped(above);
            return (
                format!(
                    "the directory {parent} above the state directory {named} does not stand, and a bind \
                     makes the state directory alone"
                ),
                Slip::of(
                    format!(
                        "no entry stands at {parent}, or the entry there is a link that leads to none"
                    ),
                    format!(
                        "make {parent} first, as a directory that root alone owns and can write, or name a \
                         --state-dir under a directory that stands"
                    ),
                ),
            );
        }
        (error.to_string(), state_dir_refused(arguments, &error))
    })
}

fn lines_of(file: impl std::fmt::Display) -> String {
    format!("write the lines of {file} as kestrike-bind --help lists them")
}

fn link_loop() -> io::ErrorKind {
    io::Error::from_raw_os_error(libc::ELOOP).kind()
}

fn manifest_file_slip(
    path: &Path,
    step: ManifestStep,
    kind: io::ErrorKind,
    os_error: Option<i32>,
) -> Option<Slip> {
    let file = path.display();
    let named = "give --wc-manifest the path of the manifest's own regular file";
    match (step, kind) {
        (ManifestStep::Identity, kind) => Slip::of(
            format!(
                "the tool opened {file} and could not read the device, the inode or the mount ID of \
                 the opened file or of its pin, so it could not hold the two to one file; the failed \
                 read's error is of the kind {kind:?}"
            ),
            "run the bind again; where the line stays, escalate with this output to the owner of \
             the host's bindings",
        ),
        (_, io::ErrorKind::NotFound) => Slip::of(format!("no file stands at {file}"), named),
        (ManifestStep::Open, kind) if kind == link_loop() => Slip::of(
            format!(
                "{file} is a symbolic link, which the open with O_NOFOLLOW refuses, or its path \
                 passes more links than the kernel follows"
            ),
            named,
        ),
        (ManifestStep::Open, io::ErrorKind::InvalidData) => Slip::of(
            format!(
                "{file} is no regular file, as a directory, a FIFO, a socket or a device is, or \
                 the reopen of its pin through /proc/thread-self/fd reached another file"
            ),
            named,
        ),
        (_, io::ErrorKind::NotADirectory) => Slip::of(
            format!(
                "an entry above {file}, or {file} named with a trailing separator, is no directory"
            ),
            named,
        ),
        (step, io::ErrorKind::PermissionDenied) => {
            Slip::of(format!("the {step} of {file} was denied permission"), named)
        }
        (ManifestStep::Read, io::ErrorKind::InvalidData) => {
            Slip::of(format!("{file} holds bytes outside UTF-8"), lines_of(&file))
        }
        (ManifestStep::Read, io::ErrorKind::FileTooLarge) => Slip::of(
            format!("{file} holds more than {MANIFEST_BYTES} bytes, the most a manifest holds"),
            lines_of(&file),
        ),
        (step, kind) => {
            let error = os_error.map_or_else(|| kind.into(), io::Error::from_raw_os_error);
            Slip::of(
                format!("the {step} of {file} answered {error}"),
                format!("{named}; where it names that file, {ESCALATE}"),
            )
        }
    }
}

fn manifest_slip(path: &Path, error: &WcError) -> Option<Slip> {
    let file = path.display();
    let reinstall = format!(
        "have the approving deployment install the manifest again as a file root owns and alone \
         can write, and give --wc-manifest {file}"
    );
    match error {
        WcError::ManifestFile {
            step,
            kind,
            os_error,
        } => manifest_file_slip(path, *step, *kind, *os_error),
        WcError::Manifest("mode") => Slip::of(
            format!(
                "{file} grants its group or other users write permission, so another user could \
                 have changed it"
            ),
            reinstall,
        ),
        WcError::Manifest("owner") => Slip::of(
            format!("{file} is owned by another user than root"),
            reinstall,
        ),
        WcError::Manifest("line") => Slip::of(
            format!("a line of {file} that is not whitespace alone holds no ="),
            lines_of(&file),
        ),
        WcError::Manifest("key") => Slip::of(
            format!(
                "a line of {file} holds a key other than the four the manifest takes: kernel, \
                 config_sha256, patch and module"
            ),
            lines_of(&file),
        ),
        WcError::Manifest(key @ ("kernel" | "config_sha256" | "patch")) => Slip::of(
            format!("the {key}= line of {file} is absent, stands twice, is empty or holds a ="),
            format!(
                "write one {key}= line in {file} whose value holds no =, as kestrike-bind --help \
                 lists it"
            ),
        ),
        WcError::ManifestModule(ModuleLine::Form) => Slip::of(
            format!(
                "a module= line of {file} is not <name>:<file>:<sha256>:<srcversion> with a name \
                 of ASCII letters, digits and _, an absolute file, and a digest and a srcversion \
                 that are not empty"
            ),
            format!("write each module= line of {file} in that form"),
        ),
        WcError::ManifestModule(ModuleLine::Equals) => Slip::of(
            format!("a module= line of {file} holds a = in its value"),
            format!("take the = out of the file, digest or srcversion of that line of {file}"),
        ),
        WcError::ManifestModule(ModuleLine::Repeated(name)) => Slip::of(
            format!("the module {name} stands on two module= lines of {file}"),
            format!("keep one module={name}: line in {file}, the approved module's"),
        ),
        WcError::Manifest(_)
        | WcError::Kernel(_)
        | WcError::Interface(_)
        | WcError::Module(_)
        | WcError::Loaded(_)
        | WcError::Mapping
        | WcError::Unverifiable => None,
    }
}

fn module_file_slip(path: &Path, read: &io::Result<std::fs::Metadata>, owner: u32) -> Option<Slip> {
    let file = path.display();
    let installed = || {
        format!(
            "install the approved module file at {file} as a file root owns and alone can write, or \
         give --wc-manifest the manifest the approving deployment wrote for the installed file"
        )
    };
    match read {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Slip::of(format!("the module file {file} is absent"), installed())
        }
        Err(error) => Slip::of(
            format!("the module file {file} could not be read: {error}"),
            installed(),
        ),
        Ok(meta) => {
            let mut causes = Vec::new();
            if meta.uid() != owner {
                causes.push(format!("user {} owns it", meta.uid()));
            }
            if meta.mode() & 0o022 != 0 {
                let mode = meta.mode() & 0o7777;
                causes.push(format!(
                    "its group or other users can write it (mode {mode:04o})"
                ));
            }
            (!causes.is_empty()).then(|| Slip {
                cause: format!("the module file {file}: {}", causes.join(", and ")),
                remedy: installed(),
            })
        }
    }
}

fn module_refusal(path: &Path, owner: u32) -> Option<(String, Slip)> {
    let slip = module_file_slip(path, &std::fs::metadata(path), owner)?;
    let first = format!(
        "kestrike-bind: {} must be root-owned and writable by root only",
        path.display()
    );
    Some((first, slip))
}

impl Arguments {
    fn manifest(&self) -> Option<&Path> {
        match &self.action {
            Action::Bind(path) => Some(path),
            Action::Release => None,
        }
    }

    fn reads_record(&self) -> bool {
        matches!(self.action, Action::Release) || self.earlier_boot
    }

    fn record(&self) -> String {
        escaped_path(&mappings_path(&self.state_dir)).to_string()
    }

    fn whose(&self) -> String {
        match self.manifest() {
            Some(path) => format!("the manifest {}", path.display()),
            None => format!("the manifest the record {} holds", self.record()),
        }
    }

    fn others_given(&self) -> Option<String> {
        (self.others.iter())
            .map(|other| Some(format!(" --other-state-dir {}", shell_word(other)?)))
            .collect()
    }

    /// Whether the `--state-dir` and every `--other-state-dir` are absolute. A command reads a relative one
    /// from its working directory, so the same words name another directory where the command starts
    /// elsewhere.
    fn absolute(&self) -> bool {
        self.state_dir.is_absolute() && self.others.iter().all(|o| o.is_absolute())
    }

    fn release_command(&self) -> String {
        let same = "kestrike-bind --release and the same --state-dir and --other-state-dir \
                    arguments this command gave";
        match (shell_word(&self.state_dir), self.others_given()) {
            _ if !self.absolute() => {
                format!("{same}, from the working directory this command ran in")
            }
            (Some(state_dir), Some(others)) => {
                format!("kestrike-bind --release --state-dir {state_dir}{others}")
            }
            _ => same.to_owned(),
        }
    }

    /// What a remedy calls the arguments of a command that it sends again as it was given.
    fn same_arguments(&self) -> &'static str {
        match self.absolute() {
            true => "the same arguments",
            false => "the same arguments, from the working directory this command ran in",
        }
    }

    fn others_named(&self) -> String {
        let named: Vec<String> = (self.others.iter())
            .map(|o| escaped_path(o).to_string())
            .collect();
        let relative = match self.others.iter().any(|other| other.is_relative()) {
            true => ", each relative one read from the working directory this command ran in",
            false => "",
        };
        format!("{}{relative}", named.join(", "))
    }

    fn selector(&self) -> &'static str {
        match self.serial {
            Some(_) => "--serial",
            None => "--volume",
        }
    }

    fn looked_up(&self) -> String {
        match (&self.serial, &self.volume) {
            (Some(serial), _) => format!("{serial}, the --serial"),
            (None, Some(volume)) => match serial_of(volume) {
                Some(serial) => format!("{serial}, the vol form of --volume {volume}"),
                None => format!("of --volume {volume}"),
            },
            (None, None) => "of the --volume".to_owned(),
        }
    }
}

fn identity_rows(fact: fn(&'static str, (u16, u16)) -> String) -> String {
    let rows: Vec<String> = identities()
        .map(|(kind, model, pci)| format!("{kind} {}", fact(model, pci)))
        .collect();
    rows.join(", ")
}

fn held_elsewhere(device: &str, restored: &str, arguments: &Arguments) -> String {
    let others = match arguments.others.is_empty() {
        true => String::new(),
        false => format!(
            "; look in the directories this command gave as --other-state-dir: {}",
            arguments.others_named()
        ),
    };
    format!(
        "where a bind under another state directory holds the {device}, that bind stands, and \
         kestrike-bind --release --state-dir <that directory>, with --other-state-dir for each \
         other owner's state directory, once its owner confirms the binding and its dataplane \
         has stopped, and with the record unchanged and every other bind, release and client \
         start kept off that directory from the confirmation until the release takes its lock, \
         returns {restored}; where the confirmation or that hold cannot be kept, release nothing \
         and escalate with this output to the owner of the host's bindings{others}"
    )
}

fn identity_slip(error: &IdentityError, arguments: &Arguments) -> Option<Slip> {
    let looked_up = arguments.looked_up();
    match error {
        IdentityError::NotFound => Slip::of(
            format!(
                "no controller on the kernel's nvme driver, which /sys/class/nvme lists, carries \
                 the serial {looked_up}; a controller on vfio-pci or on no driver has no entry \
                 in that listing"
            ),
            format!(
                "give the --volume, and for an instance storage disk the --serial, of a volume \
                 attached to this instance; or, {}",
                held_elsewhere("volume", "the controller to nvme", arguments)
            ),
        ),
        IdentityError::Duplicate => Slip::of(
            format!("more than one NVMe controller carries the serial {looked_up}"),
            format!("find why more than one controller reports that serial, or {ESCALATE}"),
        ),
        IdentityError::KindModel {
            kind,
            read: Some(model),
        } => {
            let cause = format!("the controller's model {model:?} is no model of --kind {kind}");
            let rows = identity_rows(|model, _| format!("{model:?}"));
            let selector = arguments.selector();
            // A model that no row of any kind names leaves no `--kind` to give.
            let remedy = match identities().any(|(_, named, _)| named == model) {
                true => format!(
                    "give the --kind whose rows name that model, of these: {rows}; or the \
                     {selector} of the controller meant"
                ),
                false => format!(
                    "stop, and {ESCALATE}: this build binds a controller of a model its rows name \
                     alone, of these: {rows}; no row of any kind names the model read, and no \
                     option changes that; where the {selector} names another controller than \
                     the one meant, give the {selector} of the controller meant"
                ),
            };
            Slip::of(cause, remedy)
        }
        IdentityError::KindPci {
            kind,
            read: Some((vendor, device)),
        } => {
            let cause = format!(
                "the controller's PCI pair {vendor:04x}:{device:04x} is no pair of --kind {kind}"
            );
            // Resolution answers `KindPci` only for a controller whose model a row of the kind names, so a
            // pair that no row of any kind names leaves no other `--kind` to give.
            let remedy = match identities().any(|(_, _, pci)| pci == (*vendor, *device)) {
                true => format!(
                    "give the --kind whose rows name that pair, of these: {}; or the {} of the \
                     controller meant",
                    identity_rows(|_, (vendor, device)| format!("{vendor:04x}:{device:04x}")),
                    arguments.selector()
                ),
                false => {
                    let rows: Vec<String> = identities()
                        .filter(|(of, _, _)| of == kind)
                        .map(|(of, model, (vendor, device))| {
                            format!("{of} {model:?} {vendor:04x}:{device:04x}")
                        })
                        .collect();
                    format!(
                        "stop, and {ESCALATE}: the controller's model is a model of --kind {kind}, \
                         and under --kind {kind} this build binds a controller of such a model on \
                         the PCI pair its row names alone, of these: {}; no row of any kind names \
                         the pair read, and no option changes that; where the {selector} names \
                         another controller than the one meant, give the {selector} of the \
                         controller meant",
                        rows.join(", "),
                        selector = arguments.selector()
                    )
                }
            };
            Slip::of(cause, remedy)
        }
        IdentityError::SerialStated { kind } => Slip::of(
            format!(
                "the command gives --serial, and under --kind {kind} the controller's serial is \
                 its volume ID"
            ),
            "where --volume names the volume meant, drop --serial; for an instance storage disk, \
             give its --kind, nvme or hdd, with the serial that disk reports",
        ),
        IdentityError::SerialMissing { kind } => Slip::of(
            format!(
                "under --kind {kind} the controller's serial comes from --serial, and the command \
                 gives none"
            ),
            "give --serial with the serial the controller reports",
        ),
        IdentityError::InotifyInstance(errno) => {
            let refused = "the kernel granted the check of the volume's use no inotify instance, \
                           which it watches its configfs readings with";
            match errno {
                Some(libc::EMFILE) => Slip::of(
                    format!(
                        "{refused}; the error stands for the bound the kernel holds on the \
                         instances of one user across all of that user's processes \
                         (fs.inotify.max_user_instances) and for this process's own descriptor \
                         limit, and does not tell the two apart"
                    ),
                    format!(
                        "run the bind again once instances of the user are free, stop no \
                         process for it, and where the refusal stays {ESCALATE}; \
                         /proc/sys/fs/inotify/max_user_instances \
                         reads the bound, and the descriptors whose link under /proc/<pid>/fd \
                         reads anon_inode:inotify show which processes hold instances \
                         (RB-bind-volume step 3, for a bind of an ebs volume)"
                    ),
                ),
                Some(libc::ENFILE) => Slip::of(
                    format!("{refused}; the host's limit of open files is reached"),
                    ESCALATE,
                ),
                Some(libc::ENOMEM) => Slip::of(
                    format!("{refused}; the kernel had no memory for one"),
                    ESCALATE,
                ),
                _ => Slip::of(refused, ESCALATE),
            }
        }
        IdentityError::VolumeId
        | IdentityError::SerialGrammar
        | IdentityError::KindModel { read: None, .. }
        | IdentityError::KindPci { read: None, .. }
        | IdentityError::Namespaces(_)
        | IdentityError::Attribute(_)
        | IdentityError::InUse(_)
        | IdentityError::Unverifiable(_)
        | IdentityError::Substituted(_)
        | IdentityError::OpenFile(_) => None,
    }
}

const LISTED: usize = 8;

fn class_text(label: &str, class: &EniClass) -> String {
    let shown = &class.listed[..class.listed.len().min(LISTED)];
    let mut text = match (shown.is_empty(), class.whole) {
        (true, true) => "none".to_owned(),
        (true, false) => "unread".to_owned(),
        (false, _) => shown.join(", "),
    };
    if class.listed.len() > LISTED {
        text += &format!(", and {} more", class.listed.len() - LISTED);
    }
    if !shown.is_empty() && !class.whole {
        text += ", and the rest unread";
    }
    format!("{label}: {text}")
}

/// The slip of a request that holds a `--peer` address of no single station: each such address once, in the
/// order of its first place in the command, the first [`LISTED`] of them with the count of the rest. `None`
/// where every peer names one station.
fn stationless_slip(peers: &[Ipv4Addr]) -> Option<Slip> {
    let mut seen = BTreeSet::new();
    let refused: Vec<Ipv4Addr> = (peers.iter().copied())
        .filter(|&peer| !one_station(peer) && seen.insert(peer))
        .collect();
    if refused.is_empty() {
        return None;
    }
    let shown: Vec<String> = (refused.iter().take(LISTED))
        .map(Ipv4Addr::to_string)
        .collect();
    let mut named = shown.join(", ");
    if refused.len() > LISTED {
        named += &format!(", and {} more", refused.len() - LISTED);
    }
    Slip::of(
        format!(
            "the --peer addresses {named} name no single station: each is the unspecified \
             address, a loopback address, a multicast address or the limited broadcast address"
        ),
        "give each --peer the IPv4 address of one peer's interface",
    )
}

fn classes_slip(condition: &str, classes: &EniClasses) -> Option<Slip> {
    let each = [&classes.defaults, &classes.tables, &classes.rules];
    let remedy = match each
        .iter()
        .all(|class| class.whole && class.listed.is_empty())
    {
        true => format!(
            "{ESCALATE}: the ip listings of this run held no entry of the three classes, and \
             kestrike-bind --help states what a bind admits of an ENI's routes and rules"
        ),
        false => format!(
            "{ESCALATE}: a bind takes the interface only while none of the three classes holds \
             an entry; on a host whose network service configures every ena device, as \
             amazon-ec2-net-utils does on Amazon Linux 2023, that service writes such entries, \
             and writes them again when the interface returns to ena at a release, until the \
             deployment takes the interface out of that service (RB-bind-volume, for a bind of \
             an ebs volume)"
        ),
    };
    Slip::of(
        format!(
            "{condition}; of that interface the ip listings of this run read {}; {}; {}",
            class_text("main-table default routes", &classes.defaults),
            class_text("routes of other tables", &classes.tables),
            class_text("rules that name it", &classes.rules),
        ),
        remedy,
    )
}

/// `UNSHOWN` describes a `leader_network` refusal ahead of an address, route or neighbor read.
const UNSHOWN: &str = "the tool could not show, from the mount table and the namespace files of /proc, that \
                       its thread runs in its process's network namespace";

fn unverifiable(what: &str) -> Option<String> {
    let state = match what {
        "master" => {
            "the interface is a port of a bond, a bridge or a VRF, or its master link could not \
             be read as absent"
        }
        "upper" => {
            "another device is stacked on the interface, as a VLAN or a macvlan is, or the \
             interface's sysfs directory could not be listed"
        }
        "label" => {
            "an IPv4 address of the interface carries a label other than the interface's name, \
             as ens6:1 is, or none"
        }
        "scope" => {
            "an IPv4 address of the interface lists no scope or another scope than global, or \
             lies inside 127.0.0.0/8"
        }
        "peer" => "an IPv4 address of the interface names a peer",
        "broadcast" => {
            "the link is up and an IPv4 address of the interface is the broadcast address of \
             another of its addresses, that address's brd or the last address of its prefix"
        }
        "deprecated" => "an IPv4 address of the interface is deprecated",
        "ipv6" => {
            "the interface holds an IPv6 address other than one link-local address, or an IPv6 \
             address arrived on it between the tool's two reads of its addresses, where a second \
             bind can pass"
        }
        "text" => {
            "a line behind the routes of the IPv4 ip listing opens with no index, as the words \
             behind a newline in the device name of an IPv4 rule print, or an alternative name \
             of the interface holds a line feed or no word"
        }
        "tables" => {
            "the IPv4 route listings show no route with no encapsulation that lists a table, or \
             the IPv6 route listing holds a route with no table, or, in a network namespace \
             that holds an IPv6 address, or that holds none while the kernel's own listing of \
             its IPv6 routes holds a route, no route outside the main table, as where the \
             host's table names file names a table all"
        }
        "network" => UNSHOWN,
        "name" => {
            "the host's uevent counter could not be read as a number, or moved while the tool \
             read the interface's network state, as an event of any device of the host moves it"
        }
        "version" => {
            "the host's ip is no iproute2 6.2.0 or newer, or ip -V did not print its version in \
             the one form the tool takes, or its run failed or wrote to its standard error"
        }
        "ip" | "flags" | "mtu" | "addresses" | "route" | "ipv6_route" | "class/net"
        | "neighbors" => {
            let changed = match what {
                "flags" | "mtu" => "",
                _ => {
                    ", or the host's devices or tables changed during the read, which left \
                     what it read unconfirmed"
                }
            };
            let unshown = match what {
                "addresses" | "route" | "neighbors" => {
                    format!("; or, ahead of that read, {UNSHOWN}")
                }
                _ => String::new(),
            };
            return Some(format!(
                "the tool could not read the part of the interface's network state that the \
                 word {what} names, or read it in a form it does not take{changed}{unshown}"
            ));
        }
        _ => return None,
    };
    let listing = match what {
        "label" | "scope" | "peer" | "deprecated" | "broadcast" => "ip -4 addr show dev <device>",
        "ipv6" => "ip -6 addr show dev <device>",
        "master" => "ip link show dev <device>",
        "upper" => "ls /sys/class/net/<device>",
        _ => return Some(state.to_owned()),
    };
    Some(format!("{state}; {listing} shows it"))
}

fn eni_slip(error: &EniError, arguments: &Arguments, classes: &EniClasses) -> Option<Slip> {
    let eni = arguments.eni.as_deref().unwrap_or_default();
    match error {
        EniError::Management => classes_slip(
            &format!(
                "the kernel's route tables hold a main-table IPv4 route to the destination \
                 0.0.0.0, as a default route is, or an IPv6 default route on the interface of \
                 --eni {eni}, as on an interface that manages the host"
            ),
            classes,
        ),
        EniError::Unverifiable("routes") => classes_slip(
            &format!(
                "a route of the interface of --eni {eni} lies outside what a release restores, \
                 a route of the host stands beside one of its routes or could leave with the \
                 interface or its addresses, the IPv4 listing of every table holds a route \
                 under the interface's name that the IPv4 listing by device does not, the \
                 kernel's own listing of its IPv6 routes, /proc/net/ipv6_route, holds a line on \
                 the interface that the IPv6 ip listing does not account for, or a route of a \
                 listing could not be read; kestrike-bind --help states the routes a bind admits"
            ),
            classes,
        ),
        EniError::Unverifiable("rules") => classes_slip(
            &format!(
                "a word behind the priority of an IPv4 rule that the capture read is the name of \
                 the interface of --eni {eni}, a word of one of its altnames or one of its \
                 addresses, as a table's or a protocol's name can be, or the iif or oif of a \
                 rule of either family is, whole, that name or one of its altnames, or the src \
                 or dst of an IPv6 rule is the interface's link-local address, or the iif or oif \
                 of a rule of either family stands without the kernel's mark of a detached name \
                 and no link of the link listing of that rule's own ip process holds that name, \
                 as a rule made by an alternative name that was then taken off its device does \
                 until the rule is removed or a device holds the name again, or a rule of a \
                 JSON rule listing stands outside the form the tool takes"
            ),
            classes,
        ),
        EniError::Unverifiable(what) => {
            let remedy = match arguments.action {
                Action::Release => format!(
                    "{ESCALATE}, and leave the record {} in place",
                    arguments.record()
                ),
                Action::Bind(_) => ESCALATE.to_owned(),
            };
            Slip::of(unverifiable(what)?, remedy)
        }
        EniError::Attribute("local-ipv4s") => Slip::of(
            format!(
                "the instance metadata's local-ipv4s of --eni {eni} is not one IPv4 address \
                 inside the interface's subnet, or the interface does not hold that address, as \
                 an interface that no network service configures holds none until the \
                 deployment sets it; ip -4 addr show dev <device> lists the interface's addresses"
            ),
            ESCALATE,
        ),
        EniError::NotFound => Slip::of(
            format!(
                "the instance metadata lists no interface {eni}, or no network device of this host \
                 carries its MAC"
            ),
            format!(
                "give the --eni of an interface attached to this instance; or, {}",
                held_elsewhere("interface", "the interface to ena", arguments)
            ),
        ),
        EniError::Primary => Slip::of(
            format!("--eni {eni} is the instance's primary interface, device 0 of network card 0"),
            "give the --eni of the dataplane interface, a secondary one",
        ),
        EniError::NextHop(hop) => {
            let peers: Vec<String> = arguments.peers.iter().map(Ipv4Addr::to_string).collect();
            Slip::of(
                format!(
                    "the next hop {hop} toward the --peer addresses {} stayed unresolved through \
                     the bind's rounds of solicitation",
                    peers.join(", ")
                ),
                "give --peer addresses the ENI's subnet reaches, each peer, or the gateway toward \
                 it, up",
            )
        }
        EniError::Id
        | EniError::Metadata(_)
        | EniError::Duplicate
        | EniError::Attribute(_)
        | EniError::NotEna
        | EniError::Neighbor(_)
        | EniError::Limit(_)
        | EniError::Names(_) => None,
    }
}

fn bind_slip(
    error: &BindError,
    arguments: &Arguments,
    manifest: Option<&WcManifest>,
    classes: &EniClasses,
) -> Option<Slip> {
    let dir = escaped_path(&arguments.state_dir);
    let record = arguments.record();
    let release = arguments.reads_record();
    let others = arguments.others_named();
    let others_given = !arguments.others.is_empty();
    match error {
        BindError::AlreadyBound { .. } => Slip::of(
            format!(
                "an entry other than a symbolic link stands at {record}, where a bind records \
                 its devices; the bind reads neither its contents nor its boot"
            ),
            format!(
                "a release of a record of this boot restores every device the record names, except a \
                 device whose PCI function has left the host, which it skips, so \
                 compare the record with the devices this bind meant, as RB-bind-volume step 3 \
                 states for a volume of kind ebs and with the owner of the host's bindings for any \
                 other bind, and keep every other bind, release and client start off the \
                 directory from that compare until \
                 the release takes its lock; make a release or a bind below only where no \
                 hosted client ran on this boot of the host, as the Entry conditions of \
                 RB-bind-volume ask ahead of each, and where one ran or that cannot be shown, \
                 release nothing, leave the file in place and escalate with this output to the \
                 owner of the host's bindings; where the record names those devices and no other \
                 and their dataplane has stopped, release it with {}, and with --other-state-dir \
                 for each other owner's state directory that this command did not give; where \
                 the record's volume was detached from the instance inside this boot, give that \
                 release --volume with that volume's ID and --detached as well, so that it writes \
                 to no controller that stands at the recorded address; where \
                 it records a binding of an earlier boot of this instance, as a reboot leaves it \
                 in a state directory that it keeps, and names the devices of this bind, run \
                 this bind with --earlier-boot, which binds each device where it stands over \
                 that record; where such a record names other devices, run that same release, \
                 which clears the \
                 record where each device it names is on its kernel driver and prints cleared \
                 the record of the earlier boot, and run this bind again; where the volume of \
                 such a record was detached from the instance and stays detached, give that \
                 release --volume with that volume's ID and --detached, which clears the \
                 record where no PCI function stands at the recorded address and no controller \
                 on nvme carries the recorded serial; where \
                 this bind belongs to another directory, give that one as --state-dir, {KEPT_LISTED}; where \
                 that release refuses the record, or where the record, the binding or its stop \
                 cannot be confirmed, escalate with this output to the owner of the host's \
                 bindings, and leave the file in place",
                arguments.release_command()
            ),
        ),
        BindError::Request if arguments.peers.len() > MAX_PEERS => Slip::of(
            format!(
                "the command gives {} --peer addresses, more than {MAX_PEERS}",
                arguments.peers.len()
            ),
            format!("give at most {MAX_PEERS} --peer addresses"),
        ),
        BindError::Request => stationless_slip(&arguments.peers),
        BindError::Mappings(MappingsError::Io(read)) if StateDirRefusal::of(read).is_some() => {
            other_state_dir_slip(StateDirRefusal::of(read)?)
        }
        BindError::Mappings(MappingsError::Io(read)) if Unruled::of(read).is_some() => {
            unruled_slip(Unruled::of(read)?, arguments)
        }
        BindError::Mappings(MappingsError::Io(read)) if read.kind() == io::ErrorKind::NotFound => {
            let unlicensed = match arguments.earlier_boot {
                true => {
                    "; where that is the directory given, no record licenses a bind with \
                     --earlier-boot, as where the directory was never bound, a release removed \
                     its record or a reboot emptied it, and the bind is made without the option"
                }
                false => "",
            };
            match (release, others_given) {
                (true, false) => Slip::of(
                    format!("the state directory {dir} holds no record named mappings"),
                    format!("give --state-dir the directory the bind was made with{unlicensed}"),
                ),
                (true, true) => Slip::of(
                    format!(
                        "the state directory {dir} holds no record named mappings, or an \
                         --other-state-dir names no directory: {others}"
                    ),
                    format!(
                        "give --state-dir the directory the bind was made with, and each \
                         --other-state-dir another owner's state directory{unlicensed}"
                    ),
                ),
                (false, true) => Slip::of(
                    format!("an --other-state-dir names no directory: {others}"),
                    "give each --other-state-dir another owner's state directory",
                ),
                (false, false) => None,
            }
        }
        BindError::Mappings(MappingsError::Format("state directory")) if others_given => Slip::of(
            format!(
                "an --other-state-dir names an entry that is no directory, or one replaced \
                     during the check: {others}"
            ),
            "give each --other-state-dir another owner's state directory",
        ),
        BindError::Mappings(
            error @ (MappingsError::Version
            | MappingsError::OtherVersion { .. }
            | MappingsError::Instance),
        ) => record_slip(error, arguments),
        BindError::EarlierBoot(kept) => earlier_boot_slip(kept, arguments),
        BindError::Lock(held) if contended(held) => {
            let lock = arguments.state_dir.join(LOCK_NAME);
            let lock = escaped_path(&lock);
            let kept = format!(
                "leave {lock} in place: behind a removed lock file the next command locks a new \
                 file while the holder keeps the old one"
            );
            let remedy = match matches!(arguments.action, Action::Release) {
                true => format!(
                    "{kept}; the holder's end licenses no further release, since the record the \
                     directory then holds can be another binding's: {ESCALATE}, and leave the \
                     record {record} in place"
                ),
                false => format!(
                    "{kept}; run the bind again only once a holder that is a bind or a release \
                     of this directory has ended, and behind any other holder, a \
                     kestrike-client and a kestrike-soak run among them, {ESCALATE}; \
                     RB-bind-volume step 3 reads the lock's holder for a bind of an ebs volume"
                ),
            };
            Slip::of(
                format!(
                    "another process holds a lock this command takes: the lock file {lock} of \
                     the state directory, which a bind or a release of that directory, a \
                     kestrike-client started with its mappings file and a kestrike-soak run each \
                     keep until their process exits; or, behind that lock, the lock of one of \
                     this command's devices under {DEVICE_LOCKS}, which a command of another \
                     state directory holds"
                ),
                remedy,
            )
        }
        BindError::EarlierRecord(unmet) => earlier_record_slip(*unmet, arguments),
        BindError::Marked(refusal) => marked_slip(refusal, arguments),
        BindError::Root { state_dir, rule } => root_slip(state_dir, *rule),
        BindError::EarlierKept { error: full, .. } | BindError::Lock(full)
            if arguments.earlier_boot && unwritable(full) =>
        {
            let file = match error {
                BindError::Lock(_) => format!(
                    "the lock file {} of the state directory, or behind it the lock of one of \
                     this command's devices under {DEVICE_LOCKS}, was not opened for writing",
                    escaped_path(&arguments.state_dir.join(LOCK_NAME))
                ),
                _ => format!(
                    "the record {record} was not written, and a record of the earlier boot stands \
                     there"
                ),
            };
            Slip::of(
                format!("{file}: {}; no driver write was made", full.kind()),
                "give the file system of that file room, or mount it for writing; behind this \
                 exit status 75 the unit kestrike-bind.service tries this command again 60 \
                 seconds later, four starts in all, and behind the fourth RB-bind-volume's \
                 section The bind at boot states the start by hand",
            )
        }
        BindError::OtherVolume { expected, recorded } => {
            let names = match recorded {
                Some(volume) => format!("the volume {volume}"),
                None => "no volume, as the record of an ENI alone does".to_owned(),
            };
            Slip::of(
                format!("the record {record} names {names}, and --volume gave {expected}"),
                left_in_place(&record),
            )
        }
        BindError::OtherIdentity { expected, recorded } => Slip::of(
            format!(
                "the record {record} is the one of {recorded}, and --record gave {expected}: a \
                 device that one of the two leaves out makes another record of it"
            ),
            left_in_place(&record),
        ),
        BindError::Unidentified { state, shown } => {
            let read = match shown {
                Unshown::Recorded(serial) => format!(
                    "the record states the serial {serial} for it, which is not the one of the \
                     record's own volume"
                ),
                Unshown::At(at) => format!(
                    "the look for the controller of the recorded volume gave the address {at}"
                ),
                Unshown::Serial(Some(serial)) => format!(
                    "the controller there shows the serial {serial}, and the record states another"
                ),
                Unshown::Serial(None) => "no serial could be read of a controller on the PCI \
                                          function that stands there"
                    .to_owned(),
                Unshown::Look(error) => format!(
                    "the look for the controller of the recorded volume ended with identity: {error}"
                ),
                Unshown::Nothing(driver) => format!(
                    "it was read on {}, where it shows no serial and no MAC, and the record states \
                     no mark for it",
                    driver.as_deref().unwrap_or("no driver")
                ),
            };
            let again = match shown {
                Unshown::Nothing(_) => {
                    "; a release with --record refuses under this record for as long as the device \
                     is off its kernel driver"
                }
                _ => "",
            };
            Slip::of(
                format!(
                    "the device at {} is not shown to be the one that the record {record} names: \
                     {read}; no driver file was written",
                    state.bdf
                ),
                format!("{ESCALATE}, and leave the record {record} in place{again}"),
            )
        }
        BindError::Unmarked { bdf } => Slip::of(
            format!(
                "the bind read no inode number of a directory at /sys/bus/pci/devices/{bdf}, the mark \
                 that its record states for the PCI function there; it wrote no record and no driver \
                 file"
            ),
            format!(
                "run the bind again once /sys/bus/pci/devices/{bdf} lists the function's directory \
                 with no mount over it; where the bind refuses again, {ESCALATE}"
            ),
        ),
        BindError::Exchanged { bdf } => Slip::of(
            format!(
                "/sys/bus/pci/devices/{bdf} showed another inode number than the mark the bind \
                 recorded for that address, or none, behind the bind's second check of that device, \
                 with no driver file of it written, or behind the bind's move: the bind could not \
                 confirm that the function it checked still stands at this address; the bind \
                 restored each device it moved, and no record of this boot stands at {record}; for \
                 a bind with --earlier-boot a record of the earlier boot stands there"
            ),
            format!(
                "run the bind again once the volume's or the ENI's attachment stands; where the bind \
                 refuses again, {ESCALATE}"
            ),
        ),
        BindError::Wc(WcError::Kernel(fault)) => kernel_slip(fault, arguments),
        BindError::Wc(WcError::Interface(symbol)) => interface_slip(symbol, arguments, manifest),
        BindError::Wc(WcError::Loaded(name)) => loaded_slip(name, arguments, manifest),
        BindError::Wc(WcError::Module(name)) => module_slip(name, arguments, manifest),
        BindError::Posture => posture_slip(arguments),
        BindError::Identity(error) => identity_slip(error, arguments),
        BindError::OtherOwner {
            bdf,
            state_dir,
            record,
        } => other_owner_slip(bdf, state_dir, record, arguments),
        BindError::Eni(error) => eni_slip(error, arguments, classes),
        BindError::IpVersion(read) => {
            // The slip of `version`, with the error of this run's read behind its cause.
            let mut slip = eni_slip(&EniError::Unverifiable("version"), arguments, classes)?;
            slip.cause = format!(
                "{}; the tool's read of ip -V ended with: {read}",
                slip.cause
            );
            Some(slip)
        }
        BindError::Wc(
            WcError::Manifest(_)
            | WcError::ManifestFile { .. }
            | WcError::ManifestModule(_)
            | WcError::Mapping
            | WcError::Unverifiable,
        )
        | BindError::Mappings(_)
        | BindError::Lock(_)
        | BindError::RecordChanged { .. }
        | BindError::Changed
        | BindError::Group
        | BindError::Host
        | BindError::NotRecorded(_)
        | BindError::Network(_)
        | BindError::Unrestored(_)
        | BindError::VfioInUse
        | BindError::VfioGroup(_)
        | BindError::EarlierKept { .. }
        | BindError::Step { .. } => None,
    }
}

fn unwritable(error: &io::Error) -> bool {
    use io::ErrorKind::{QuotaExceeded, ReadOnlyFilesystem, StorageFull};
    matches!(
        error.kind(),
        StorageFull | QuotaExceeded | ReadOnlyFilesystem
    )
}

fn contended(held: &io::Error) -> bool {
    held.kind() == io::ErrorKind::WouldBlock
        && held.raw_os_error().is_none()
        && held.get_ref().is_none()
}

const GIVE: &str = "give that one as --state-dir";

/// What stands behind each offer of another `--state-dir` in a remedy. The directory a command refused holds a
/// record, and a command of another directory holds its devices to that record only where the command lists
/// the directory: an `--other-state-dir` that names the command's own `--state-dir` is passed over, so a
/// command that took the offered directory and changed nothing else would list the refused one nowhere.
const KEPT_LISTED: &str = "name this command's --state-dir with --other-state-dir and keep every \
                      --other-state-dir of this command";

fn give() -> String {
    format!("{GIVE}, {KEPT_LISTED}")
}

fn marked_slip(refusal: &BootMarkRefusal, arguments: &Arguments) -> Option<Slip> {
    let (dir, refusal) = match refusal {
        BootMarkRefusal::Above(root, refusal) => (root, &**refusal),
        refusal => (&arguments.state_dir, refusal),
    };
    let dir = escaped_path(dir);
    let judged = match refusal {
        BootMarkRefusal::Aside(_, judged) => judged,
        judged => judged,
    };
    let kept = "this command took no device lock, read no record and wrote no driver file, no network \
                state and no record";
    match judged {
        BootMarkRefusal::Current => Slip::of(
            format!(
                "the owner of the state directory \"{dir}\" ended in this boot with no stop of its \
                 devices proven, as a killed owner does, and its devices can still write its memory; \
                 {kept}"
            ),
            "reboot the host, then bind with --earlier-boot; inside this boot release no device of \
             this directory, bind none and remove no entry of the mark's name",
        ),
        _ => Slip::of(
            format!(
                "an entry of the state directory \"{dir}\" at the name of the mark of the boot, or at \
                 a name a removal set that mark aside to, does not read as the mark of another boot, \
                 so the command cannot tell that no killed owner's devices still write its memory; \
                 {kept}"
            ),
            format!(
                "where the line above asks for a reboot of the host, reboot it, remove the entry \
                 behind the reboot where the line asks for that, then bind with --earlier-boot; where \
                 the line names a step that failed, {ESCALATE}"
            ),
        ),
    }
}

fn root_slip(state_dir: &Path, rule: RootRule) -> Option<Slip> {
    let dir = escaped_path(state_dir);
    let kept = "this command took no device lock and wrote no driver file and no record";
    match rule {
        RootRule::DriveAlone => Slip::of(
            format!(
                "{dir} is the directory of a drive that several owners share, and a network interface \
                 stands beside the drive's controller in its record or in this command: that record \
                 names the controller alone, and each owner's interface stands in the record of its \
                 own directory owner.<k> below it; {kept}"
            ),
            format!(
                "bind the drive with --volume and no --eni in {dir}, and each owner's interface with \
                 --eni and no --volume in {dir}/owner.<k>; where the record of {dir} names an \
                 interface, stop its owner and release that record first"
            ),
        ),
        RootRule::FunctionAlone => Slip::of(
            format!(
                "{dir} is an owner's directory below the directory of a shared drive, and its record \
                 or this command names a volume: an owner's record names one network interface \
                 alone; {kept}"
            ),
            format!(
                "give {dir} one --eni with its --peer addresses and no --volume; where its record names \
                 a volume, the directory above it serves no shared drive: give the drive another \
                 --state-dir, {KEPT_LISTED}"
            ),
        ),
        RootRule::Inside => Slip::of(
            format!(
                "the state directory lies inside {dir}, which holds a mappings record of its own; {kept}"
            ),
            format!(
                "give a --state-dir outside {dir}, {KEPT_LISTED}; an owner of a drive bound there takes \
                 {dir}/owner.0 to {dir}/owner.7"
            ),
        ),
    }
}

/// What a remedy tells a release that names its record's identity over a volume that was detached. The release
/// for a detached volume compares less of the record, so no remedy offers it in the place of `--record`.
const DETACHED_RELEASE: &str = "a release of a detached volume compares the volume alone and no ENI: \
                                it is another release and needs an approval of its own; stop here \
                                and escalate";

fn left_in_place(record: &str) -> String {
    kestrike::bind::left_in_place(record, &give())
}

fn other_owner_slip(
    bdf: &str,
    state_dir: &Path,
    record: &OtherRecord,
    arguments: &Arguments,
) -> Option<Slip> {
    let of = match arguments.others.iter().any(|given| given == state_dir) {
        true => "the state directory of another owner that this command names as --other-state-dir",
        false => "another owner of the same drive",
    };
    let other = format!("the record {}/mappings, of {of},", escaped_path(state_dir));
    let rules = "that owner's operator rules on that record, by a bind with --earlier-boot or a \
                 release in that directory";
    let kept = "keep every --other-state-dir of this command, and where that owner cannot be \
                reached or its command refuses as well, escalate with this output to the owner \
                of the host's bindings";
    let own = arguments.record();
    let detached = match arguments.identity {
        Some(_) => DETACHED_RELEASE,
        None => "run this release with --volume and --detached",
    };
    let (cause, remedy) = match record {
        OtherRecord::Running => {
            let (stands, earlier) = match arguments.action {
                Action::Bind(_) => ("where a device of this command stands".to_owned(), ""),
                _ => (
                    format!("which the record {own} of this release names as well"),
                    "; where this release's own record is of an earlier boot it owes no restore, \
                     so leave it in place, stop no serving owner for it, and release it again \
                     behind that owner's next planned release",
                ),
            };
            (
                format!(
                    "{other} is of the running boot of this instance and names the PCI address \
                     {bdf}, {stands}: a record of the running boot holds the device at its \
                     address, where its owner bound a device in this boot"
                ),
                format!(
                    "where the binding meant belongs to another directory, give that one as \
                     --state-dir, {KEPT_LISTED}; otherwise that owner's release, with the directories that its \
                     bind named and that stand on the host now, ends that binding and removes that record, and its \
                     operator rules on it{earlier}; a release over a record of mappings format 5 passes \
                     an address that its bound function has left and asks no other record \
                     about it, so this refusal of such a release shows that the function at \
                     {bdf} is the one its own record's bind moved, or that it shows no mark; \
                     {kept}"
                ),
            )
        }
        OtherRecord::Named { boot, at } => {
            let names = match (&arguments.volume, &arguments.eni) {
                (Some(_), None) => "the serial of this command's controller",
                (None, Some(_)) => "the ID of this command's ENI",
                _ => "the serial of this command's controller or the ID of its ENI",
            };
            (
                format!(
                    "{other} is of the earlier boot {boot} of this instance and names {names}, \
                     the device at {bdf}, which that record names at {at}: a record of an \
                     earlier boot holds against a bind the device that carries its serial or \
                     its ENI ID, at whatever address that device stands"
                ),
                format!(
                    "where the binding meant belongs to another directory, give that one as \
                     --state-dir, {KEPT_LISTED}; where two state directories name one device, {rules}; {kept}"
                ),
            )
        }
        OtherRecord::Unheld { boot } => (
            format!(
                "{other} is of the earlier boot {boot} of this instance and names the PCI \
                 address {bdf}, which the record {own} of this release names for another \
                 device, and this release does not hold what stands there to its record: its \
                 own record is of mappings format 4 and states no mark of the device, and the \
                 address is empty, or its function carries no vfio-pci override and is on no \
                 driver, on a driver that is neither vfio-pci nor the kernel driver of its \
                 kind, or a controller on nvme that the host does not show under the recorded \
                 volume's serial"
            ),
            format!(
                "a function at that address can be the device that record names, so restore \
                 nothing by hand; where that record's volume or ENI stands at another address, \
                 that owner's bind with --earlier-boot replaces that record, behind which this \
                 check passes; where this release's volume was detached and the controller's \
                 address is empty, {detached}; {kept}, who \
                 rules on a reboot of the instance, behind which each of the two records is of \
                 an earlier boot and holds its device by serial and ENI ID alone"
            ),
        ),
        OtherRecord::Other => (
            format!(
                "{other} names the PCI address {bdf} of a device of this command, and it is \
                 neither of the running boot nor of an earlier boot of this instance: it holds \
                 another instance's ID, or its boot ID or the host's has another form than the \
                 kernel's"
            ),
            "a release in that directory refuses such a record, so escalate with this output \
             to the owner of the host's bindings, and keep every --other-state-dir of this \
             command"
                .to_owned(),
        ),
    };
    Slip::of(cause, remedy)
}

fn earlier_boot_slip(kept: &EarlierBoot, arguments: &Arguments) -> Option<Slip> {
    let record = arguments.record();
    let takes = match arguments.earlier_boot {
        true => "a bind with --earlier-boot binds over such a record only where",
        false => "a release clears such a record only where",
    };
    let earlier = format!(
        "the record {record} holds another boot ID than /proc/sys/kernel/random/boot_id reads, \
         as a bind of an earlier boot of this instance leaves it in a state directory that a \
         reboot keeps, and {takes}"
    );
    let mut remedy = left_in_place(&record);
    let cause = match kept {
        EarlierBoot::BootId => format!(
            "{earlier} both IDs have the kernel's form, five groups of 8, 4, 4, 4 and 12 \
             lowercase hexadecimal digits joined by hyphens: one of the two has another form"
        ),
        EarlierBoot::Serial { bdf, found } => {
            let shown = match found {
                Ok(at) => {
                    remedy = format!(
                        "the volume stands on this host, so it is not detached: where it is to \
                         be bound again, bind it again with --earlier-boot, this directory, \
                         each device that the record names and --other-state-dir for each other \
                         owner's state directory, which binds it where it stands over \
                         this record; otherwise escalate with this output to the owner of the \
                         host's bindings, and leave the record {record} in place"
                    );
                    format!("the controller at {at} carries the recorded serial")
                }
                Err(
                    error @ (IdentityError::Unverifiable(_)
                    | IdentityError::Attribute("serial")
                    | IdentityError::VolumeId
                    | IdentityError::SerialGrammar),
                ) => format!(
                    "the look for a controller of the recorded serial ended with identity: \
                     {error}, which does not show that no controller on nvme carries it"
                ),
                Err(error) => format!(
                    "a controller of this host carries the recorded serial, and the look for \
                     it ended with identity: {error}"
                ),
            };
            format!(
                "{earlier} each device it names is on its kernel driver, or, behind \
                 --detached, where the controller's PCI function has left the host and no \
                 controller on nvme carries the recorded serial: no PCI function stands \
                 at the recorded address {bdf}, and {shown}"
            )
        }
        EarlierBoot::Device {
            bdf,
            kernel,
            recorded,
            pci,
            driver,
        } => {
            let pair = match pci {
                Some((vendor, device)) => format!("the PCI pair {vendor:04x}:{device:04x}"),
                None => "no PCI pair that could be read".to_owned(),
            };
            let on = match driver {
                Some(Some(driver)) => format!("the driver {driver}"),
                Some(None) => "no driver".to_owned(),
                None => "a driver link that could not be read".to_owned(),
            };
            let agree = matches!(driver, Some(Some(on)) if on == kernel) && recorded == kernel;
            let refused = match pci.is_some() && agree {
                true => {
                    "; the three drivers agree, so the fact that failed is the PCI pair, which \
                         is none the record admits for that device"
                }
                false => "",
            };
            if *kernel == "nvme" && pci.is_none() && !arguments.detached {
                let detached = match arguments.identity {
                    Some(_) => DETACHED_RELEASE,
                    None => {
                        "give this release --volume with that volume's ID and --detached, which \
                         clears the record where no PCI function stands at the recorded address \
                         and no controller on nvme carries the recorded serial"
                    }
                };
                remedy = format!(
                    "where the record's volume was detached from the instance and stays \
                     detached, {detached}; where that volume is attached to the instance and \
                     stands at another address, a bind with --earlier-boot, this directory, each \
                     device that the record names and --other-state-dir for each other owner's \
                     state directory binds it where it stands over this record: that is another \
                     act and needs an approval of its own; {remedy}"
                );
            }
            format!(
                "{earlier} each device it names holds a PCI pair the record admits and is on \
                 its kernel driver, which the record names as its original driver: for the \
                 device at {bdf} the release read {pair} and {on}, the record names the \
                 original driver {recorded}, and the clear needs {kernel}{refused}"
            )
        }
    };
    Slip::of(cause, remedy)
}

/// `read_formats` returns each of `records` whose first line states another format, with that format, in
/// input order, each by its path as every line that names a record prints it, with the bytes outside
/// printable ASCII escaped. `read_formats` reads each distinct path once. It reads behind the refusal, with no lock held,
/// so a record can hold other bytes by then than the read that refused it found: the cause's clause says
/// that it is a later read.
fn read_formats(records: impl IntoIterator<Item = PathBuf>) -> Vec<(String, u32)> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut stated = Vec::new();
    for record in records {
        if seen.contains(&record) {
            continue;
        }
        if let Some(format) = Mappings::other_format(&record) {
            stated.push((escaped_path(&record).to_string(), format));
        }
        seen.push(record);
    }
    stated
}

fn stated_formats(stated: &[(String, u32)]) -> Option<(String, String)> {
    let mut formats: Vec<u32> = stated.iter().map(|(_, format)| *format).collect();
    formats.sort_unstable();
    formats.dedup();
    let lines: Vec<String> = (stated.iter())
        .map(|(record, format)| {
            format!(
                "the first line of {record} states format {format} at a later read with no lock held"
            )
        })
        .collect();
    let builds: Vec<String> = (formats.iter())
        .map(|format| {
            format!(
                "a kestrike-bind that writes format {format} and answers --version prints \
                 family=Mappings with writes={format}-{format}"
            )
        })
        .collect();
    (!stated.is_empty()).then(|| {
        (
            format!(
                ": {}, and this build writes format {}",
                lines.join(", "),
                kestrike::bind::MAPPINGS_VERSION
            ),
            format!(
                "; {}; a build from before that answer refuses --version with a usage line and \
                 exit status 2, and the binding's owner names the build that wrote a record",
                builds.join("; ")
            ),
        )
    })
}

fn earlier_record_slip(unmet: EarlierRecord, arguments: &Arguments) -> Option<Slip> {
    let record = arguments.record();
    match unmet {
        EarlierRecord::ThisBoot => Slip::of(
            format!(
                "the record {record} holds the boot ID that /proc/sys/kernel/random/boot_id reads, \
                 as a bind of this boot wrote it, and --earlier-boot binds only over the record of \
                 an earlier boot of this instance"
            ),
            format!(
                "leave the record {record} in place and run no bind and no release on this \
                 refusal; the bind of this boot stands, and nothing is due, only where no bind of \
                 this boot over this directory was killed, ended with no line of its own, or \
                 printed Unrestored or mappings failed, and the read of the record and its \
                 devices that RB-bind-volume gives shows each device on vfio-pci; \
                 otherwise escalate with this output to the owner of the host's bindings"
            ),
        ),
        EarlierRecord::Devices => Slip::of(
            format!(
                "the record {record} is of an earlier boot and names other devices than this \
                 command: another volume or kind, another serial than the one this bind looks up, \
                 which is the --serial or, with none, the volume ID's vol form, a controller \
                 whose serial comes from the other of those two sources, another ENI, or a \
                 volume or an ENI that only one of the two names"
            ),
            format!(
                "where this command gave another --volume, --kind, --serial or --eni than the \
                 binding of this directory by mistake, left that binding's --serial out, or gave \
                 a --serial where that binding gave none, give that binding's options and no \
                 --serial it did not give; otherwise escalate \
                 with this output to the owner of the host's bindings, and leave the record \
                 {record} in place"
            ),
        ),
    }
}

fn shown(value: &str) -> String {
    match value == value.trim() {
        true => value.to_owned(),
        false => format!("{value:?} (its white space is part of the value)"),
    }
}

fn record_slip(error: &MappingsError, arguments: &Arguments) -> Option<Slip> {
    let record = arguments.record();
    let release = arguments.reads_record();
    // A release that named its volume or its record's identity could not compare it with a record
    // whose format this build refused, its own or another owner's, and another build's
    // release knows no expected volume, so this remedy names no build. It replaces a remedy
    // that forbids a bind, an install, a reset and another state directory, and forbids them too:
    // the escalation is its one next step.
    let named = matches!(arguments.action, Action::Release)
        && (arguments.volume.is_some() || arguments.identity.is_some());
    let compared = match arguments.identity {
        Some(_) => "the identity that this release names with",
        None => "a volume from",
    };
    let uncompared = format!(
        "this build could not compare {compared} the record whose format it refused: leave each \
         record in place, run no release of it with this build or with another, and escalate with \
         this output to the owner of the host's bindings; this line clears no release and no \
         bind: make no bind, install nothing, run no reset and take no other state directory to \
         get past it"
    );
    let no_build = |slip: Slip| match named {
        true => Slip {
            remedy: uncompared.clone(),
            ..slip
        },
        false => slip,
    };
    match error {
        MappingsError::Version => format_slip(None, arguments).map(no_build),
        MappingsError::OtherVersion {
            record: format,
            build,
        } => {
            let own = release.then(|| mappings_path(&arguments.state_dir));
            let others = arguments.others.iter().map(|other| mappings_path(other));
            let (holds, named) =
                stated_formats(&read_formats(own.into_iter().chain(others))).unwrap_or_default();
            format_slip(Some((*format, *build)), arguments)
                .map(|slip| Slip {
                    cause: format!("{}{holds}", slip.cause),
                    remedy: format!("{}{named}", slip.remedy),
                })
                .map(no_build)
        }
        MappingsError::Instance if release => {
            let (cause, remedy) = MappingsError::other_instance(&record, &give());
            Slip::of(cause, remedy)
        }
        MappingsError::Instance
        | MappingsError::Boot
        | MappingsError::Io(_)
        | MappingsError::Format(_) => None,
    }
}

fn format_slip(named: Option<(u32, u32)>, arguments: &Arguments) -> Option<Slip> {
    let record = arguments.record();
    let release = arguments.reads_record();
    let others = arguments.others_named();
    let holds = match named {
        Some((format, build)) => MappingsError::formats(format, build),
        None => "holds no format= line of a format this build reads".to_owned(),
    };
    let asked = (release, arguments.others.is_empty());
    let cause = match asked {
        (true, true) => format!("the record {record} {holds}"),
        (true, false) => format!(
            "the record {record}, or the mappings record of an --other-state-dir ({others}), {holds}"
        ),
        (false, false) => format!("the mappings record of an --other-state-dir {holds}: {others}"),
        (false, true) => return None,
    };
    let Some((format, _)) = named else {
        return Slip::of(
            cause,
            "leave each record in place, make no release and no bind over it with any build, run \
             no reset and take no other state directory to get past it, and escalate with this \
             output to the owner of the host's bindings: a record that holds no one format= line \
             naming a format names no build that can take it",
        );
    };
    let states = format!(
        "this line clears no release and no bind: run no reset and take no other state directory \
         to get past it; {CROSSING} states when the host crosses and when it is withheld, as on a \
         boot on which a hosted client ran"
    );
    let remedy = match asked {
        (true, true) => format!(
            "leave the record {record} in place and have the binding's owner state what wrote it; \
             {states}; {NOT_THE_WRITER}"
        ),
        (true, false) => format!(
            "leave each record in place and have each binding's owner state what wrote it; \
             {states}; {NOT_THE_WRITER}"
        ),
        (false, _) => format!(
            "leave the record in place and have the owner of that --other-state-dir state what \
             wrote it; {states}, and it crosses one state directory, so a host on which another \
             owner's directory holds a mappings record, as one holds a record of mappings format \
             {format} here, has no crossing by it: make no bind and no release, withhold the \
             host and escalate with this output to the owner of the host's bindings"
        ),
    };
    Slip::of(cause, remedy)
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
            "install the approving deployment's file of {name}, whose SHA-256 and srcversion match \
             its line, at {file}, or give --wc-manifest the manifest the approving deployment \
             wrote for the installed file"
        ),
    )
}

fn posture_slip(arguments: &Arguments) -> Option<Slip> {
    let allow_no_iommu = arguments.allow_no_iommu;
    let posture = VfioPosture { allow_no_iommu };
    let (cause, remedy) = posture.refusal("kestrike-bind", "--allow-no-iommu");
    Slip::of(cause, remedy)
}

const RELEASED: &str = "once every binding of this host is released";

fn kernel_slip(fault: &KernelFault, arguments: &Arguments) -> Option<Slip> {
    let whose = arguments.whose();
    let release = matches!(arguments.action, Action::Release);
    let record = arguments.record();
    let again = "and run the command again";
    let same = arguments.same_arguments();
    match fault {
        KernelFault::ReleaseUnread { approved } => Slip::of(
            format!(
                "the running kernel's release in /proc/sys/kernel/osrelease could not be read, a \
                 mount covers it, or the mount table cannot be read or fails its check, so it is \
                 not compared with kernel={approved} of {whose}"
            ),
            format!(
                "run kestrike-bind in the host's own mount namespace, where \
                 /proc/sys/kernel/osrelease reads the running release, {again}"
            ),
        ),
        KernelFault::Release { running, approved } => Slip::of(
            format!(
                "the running kernel's release {running} differs from kernel={} of {whose}",
                shown(approved)
            ),
            match (release, approved.trim() == running) {
                (true, _) => format!(
                    "a bind of this boot records the running kernel's release, so this record \
                     holds another; escalate with this output to the owner of the host's \
                     bindings, and leave the record {record} in place"
                ),
                (false, true) => format!(
                    "have the approving deployment write the kernel= line of {whose} with the \
                     value {running} and no white space around it, as kestrike-bind --help \
                     lists the line"
                ),
                (false, false) => format!(
                    "give --wc-manifest the manifest the approving deployment wrote for \
                     {running}, or, {RELEASED}, boot the kernel {}",
                    shown(approved)
                ),
            },
        ),
        KernelFault::ConfigUnread { release, approved } => Slip::of(
            format!(
                "/boot/config-{release} could not be read, so its SHA-256 is not compared with \
                 config_sha256={approved} of {whose}"
            ),
            format!("restore /boot/config-{release} from the running kernel's package, {again}"),
        ),
        KernelFault::Digest {
            release: running,
            computed,
            approved,
        } => Slip::of(
            format!(
                "the SHA-256 of /boot/config-{running} is {computed}, and config_sha256 of {whose} \
                 is {}",
                shown(approved)
            ),
            match (release, approved.trim() == computed) {
                (true, _) => format!(
                    "first have each other binding of this host whose release passes under \
                     the present /boot/config-{running} released by its owner, once its \
                     dataplane has stopped; then restore that file to the \
                     configuration the binding was made under and run this release again with \
                     {same}, with every other \
                     bind, release and client start kept off the directory until it takes its \
                     lock; where such a binding cannot be released or the file cannot be \
                     restored, escalate with this output to the owner of the host's bindings, \
                     and leave the record {record} in place"
                ),
                (false, true) => format!(
                    "have the approving deployment write the config_sha256= line of {whose} \
                     with the value {computed} and no white space around it, as kestrike-bind \
                     --help lists the line"
                ),
                (false, false) => format!(
                    "give --wc-manifest the manifest the approving deployment wrote for this \
                     configuration, or, {RELEASED}, boot the kernel {running} with a \
                     /boot/config-{running} whose SHA-256 is {}",
                    shown(approved)
                ),
            },
        ),
    }
}

fn interface_slip(
    symbol: &str,
    arguments: &Arguments,
    manifest: Option<&WcManifest>,
) -> Option<Slip> {
    let config = match manifest {
        Some(manifest) => format!("/boot/config-{}", manifest.kernel),
        None => "/boot/config-<release> of the running kernel".to_owned(),
    };
    let cause = match symbol {
        "CONFIG_IOMMUFD" | "CONFIG_VFIO_DEVICE_CDEV" => format!(
            "{config} assigns {symbol}, and the tool takes a kernel whose configuration leaves \
             it unassigned"
        ),
        "CONFIG_VFIO_IOMMU_TYPE1" => {
            format!("the host has a guest IOMMU, and {config} holds {symbol} at neither y nor m")
        }
        "CONFIG_VFIO_NOIOMMU" => {
            format!("the host has no guest IOMMU, and {config} does not hold {symbol} at y")
        }
        "iommu" => format!(
            "the IOMMU class /sys/class/iommu could not be read, or a mount covers it, so the \
             tool cannot tell which VFIO backend {config} must hold"
        ),
        _ => return None,
    };
    let remedy = match (symbol, &arguments.action) {
        (_, Action::Release) => format!(
            "{ESCALATE}, and leave the record {} in place",
            arguments.record()
        ),
        ("iommu", Action::Bind(_)) => format!(
            "run kestrike-bind in the host's own mount namespace, where /sys/class/iommu reads \
             the kernel's own class; where the refusal stays, {ESCALATE}"
        ),
        (_, Action::Bind(_)) => format!(
            "{RELEASED}, boot a kernel whose configuration meets the rule kestrike-bind --help \
             states, with the manifest the approving deployment wrote for that kernel; where \
             no such kernel is approved, {ESCALATE}"
        ),
    };
    Slip::of(cause, remedy)
}

fn loaded_slip(name: &str, arguments: &Arguments, manifest: Option<&WcManifest>) -> Option<Slip> {
    let approving = "give --wc-manifest the manifest the approving deployment wrote";
    if let (Some(path), Some(manifest)) = (arguments.manifest(), manifest) {
        let path = path.display();
        match manifest.modules.iter().find(|m| m.name == name) {
            Some(line) => {
                return Slip::of(
                    format!(
                        "the manifest {path} approves {name} at srcversion {}, and \
                         /sys/module/{name}/srcversion reads none (the module is not loaded, is \
                         loaded with none, stands under a mount, or is read beside a mount table \
                         that cannot be read or fails its check) or another",
                        line.srcversion
                    ),
                    format!(
                        "where a mount covers /sys/module/{name} or the mount table cannot be \
                         read or fails its check, run kestrike-bind in the host's own mount \
                         namespace; otherwise load the approved {name} module from the approving \
                         deployment's file, \
                         whose SHA-256 and srcversion match the line for {}; where another \
                         {name} is loaded, replace it with that file {RELEASED}",
                        line.file.display()
                    ),
                );
            }
            None if name == "vfio_pci" => {
                return Slip::of(
                    format!("the manifest {path} holds no module=vfio_pci: line"),
                    format!(
                        "{approving}, which holds the approved vfio_pci module's line \
                         module=vfio_pci:<file>:<sha256>:<srcversion>"
                    ),
                );
            }
            None if VFIO_MODULES.contains(&name) => {
                return Slip::of(
                    format!(
                        "the module {name} is loaded, or its initstate could not be observed, \
                         and the manifest {path} holds no module={name}: line"
                    ),
                    format!(
                        "{approving} for the loaded modules, which holds a module={name}: line, \
                         or, {RELEASED}, unload {name}; where {name} is not loaded and a mount \
                         covers /sys/module/{name} or the mount table cannot be read or fails \
                         its check, run kestrike-bind in the host's own mount namespace"
                    ),
                );
            }
            None => {}
        }
    }
    let whose = arguments.whose();
    let same = arguments.same_arguments();
    let remedy = match arguments.manifest() {
        Some(_) => format!(
            "{approving} for the loaded modules, or, {RELEASED}, load the approved {name} module \
             from the approving deployment's file, whose SHA-256 and srcversion match its line, \
             or unload a VFIO module the manifest approves on no line"
        ),
        None => format!(
            "where a mount covers /sys/module or the mount table cannot be read or fails its \
             check, run the release in the host's own mount namespace; where the record's \
             wc.modules line names no \
             vfio_pci, change no module and escalate with this output to the owner of the host's \
             bindings; otherwise first have every other binding of this host released by its \
             owner, once its dataplane has stopped, and keep every bind and client start off \
             this host until the modules that manifest approves stand, then load those modules \
             from the approving deployment's files, whose SHA-256 and srcversion match their \
             lines, each in place of a loaded one of another srcversion, unload every other of \
             vfio, vfio_pci_core and vfio_pci, and run this release again with {same}, \
             with every other bind, release and \
             client start kept off the directory until it takes its lock; where another binding \
             cannot be released, as where its dataplane runs or its own release refuses, where \
             that hold cannot be kept, or where the modules cannot be returned to the ones that \
             manifest approves, escalate with this output to the owner of the host's bindings; \
             in each case leave the record {} in place",
            arguments.record()
        ),
    };
    let unlisted = match (arguments.manifest(), name) {
        (None, "vfio_pci") => format!(
            "the wc.modules line of the record {} names no vfio_pci",
            arguments.record()
        ),
        _ => format!(
            "the module {name} is loaded, or its state cannot be read, with no module={name}: line \
             in {whose}"
        ),
    };
    Slip::of(
        format!(
            "{unlisted}; or {whose} approves it and it is not loaded, or \
             /sys/module/{name}/srcversion reads another srcversion than its line's, or none \
             (the module is loaded with none, stands under a mount, or is read beside a mount \
             table that cannot be read or fails its check)"
        ),
        remedy,
    )
}

/// After the bind or the release returns, `ended` ignores `SIGXFSZ`, so a write past the file size limit returns
/// an error and the process keeps the operation's exit status. If setting the `SIGXFSZ` disposition fails, `ended`
/// returns the operation's status before writing output.
fn ended(
    result: Result<String, impl std::fmt::Display>,
    kept: impl IntoIterator<Item = impl std::fmt::Display>,
    asked: impl IntoIterator<Item = impl std::fmt::Display>,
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
    for (count, cause) in (1..).zip(asked) {
        lines.push_str(&format!(
            "kestrike-bind: identity: asked again what={cause} count={count}\n"
        ));
    }
    if let Err(error) = &result {
        lines.push_str(&format!("kestrike-bind: {error}\n"));
    }
    let verdict = result.map_or_else(|_| String::new(), |verdict| format!("{verdict}\n"));
    let both = !verdict.is_empty() && !lines.is_empty();
    let one = both
        && match helped(shared) {
            Ok(probed) => probed == Some(true),
            Err(_) => true,
        };
    if one {
        handed(vec![(Stream::Output, verdict), (Stream::Errors, lines)]);
        return status;
    }
    if !lines.is_empty() {
        handed(vec![(Stream::Errors, lines)]);
    }
    if !verdict.is_empty() {
        handed(vec![(Stream::Output, verdict)]);
    }
    status
}

#[derive(Clone, Copy)]
enum Stream {
    Output,
    Errors,
}

impl Stream {
    fn written(self, text: &str) -> std::io::Result<()> {
        match self {
            Self::Output => written(std::io::stdout(), text),
            Self::Errors => written(std::io::stderr(), text),
        }
    }

    fn unhelped(self, text: &str) -> std::io::Result<()> {
        match self {
            Self::Output => unhelped(std::io::stdout(), text),
            Self::Errors => unhelped(std::io::stderr(), text),
        }
    }
}

fn handed(parts: Vec<(Stream, String)>) {
    let parts = std::sync::Arc::new(parts);
    let shared = std::sync::Arc::clone(&parts);
    let helper = helped(move || {
        for (stream, text) in shared.iter() {
            let _ = stream.written(text);
        }
    });
    if helper.is_err() {
        for (stream, text) in parts.iter() {
            let _ = stream.unhelped(text);
        }
    }
}

fn ignored(signal: libc::c_int) -> std::io::Result<()> {
    // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of `signal`
    // alone.
    match unsafe { libc::signal(signal, libc::SIG_IGN) } {
        libc::SIG_ERR => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// Ignores `SIGHUP`, `SIGINT` and `SIGTERM` for the rest of the process, so a bind or a release that began ends by
/// its own outcome, also behind a lost session. A bind ended between its record and its driver write leaves a
/// record that names a controller still on `nvme`, and the next bind refuses for that record.
fn outlast_signals() {
    for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
        let _ = ignored(signal);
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

fn helped<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<Option<T>> {
    let (done, wait) = std::sync::mpsc::sync_channel(1);
    let helper = std::thread::Builder::new().name("kestrike-bind-end".to_owned());
    #[expect(
        clippy::disallowed_methods,
        reason = "kestrike-bind's entry point runs outside simulation, and the helper bounds its wait on the stream"
    )]
    let helper = helper.spawn(move || {
        let _ = done.send(work());
    })?;
    let value = wait.recv_timeout(PATIENCE);
    match value {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            HELPERS.keep_and_join_finished(Some(helper), kept_threads::forget_payload);
        }
        _ => kept_threads::forget_payload(helper.join()),
    }
    Ok(value.ok())
}

fn room(stream: std::os::fd::BorrowedFd<'_>, wait: libc::c_int) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd as _;
    let mut descriptor = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: `descriptor` is one initialized `pollfd` that names this file's open descriptor, and `poll`
    // reads and writes that one entry.
    match unsafe { libc::poll(&raw mut descriptor, 1, wait) } {
        -1 => Err(std::io::Error::last_os_error()),
        0 => Ok(false),
        _ if descriptor.revents & libc::POLLOUT != 0 => Ok(true),
        _ => Err(std::io::Error::other(format!(
            "poll reported the events {:#x} and no room for a write",
            descriptor.revents
        ))),
    }
}

fn written(stream: impl std::os::fd::AsFd, text: &str) -> std::io::Result<()> {
    let stream = stream.as_fd();
    drained(|rest| pushed(stream, rest), stream, text)
}

fn pushed(stream: std::os::fd::BorrowedFd<'_>, bytes: &[u8]) -> std::io::Result<usize> {
    use std::os::fd::AsRawFd as _;
    // SAFETY: `bytes` is a readable slice of `bytes.len()` bytes, and `stream` keeps its descriptor open
    // through the call.
    let taken = unsafe { libc::write(stream.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) };
    usize::try_from(taken).map_err(|_| std::io::Error::last_os_error())
}

fn sent(stream: std::os::fd::BorrowedFd<'_>, bytes: &[u8]) -> std::io::Result<usize> {
    use std::os::fd::AsRawFd as _;
    let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
    // SAFETY: `bytes` is a readable slice of `bytes.len()` bytes, and `stream` keeps its descriptor open
    // through the call.
    let taken = unsafe {
        libc::send(
            stream.as_raw_fd(),
            bytes.as_ptr().cast(),
            bytes.len(),
            flags,
        )
    };
    usize::try_from(taken).map_err(|_| std::io::Error::last_os_error())
}

enum Sink<'s> {
    Socket(std::os::fd::BorrowedFd<'s>),
    Regular(std::os::fd::BorrowedFd<'s>),
    Reopened(std::fs::File),
}

impl<'s> Sink<'s> {
    fn of(stream: std::os::fd::BorrowedFd<'s>) -> std::io::Result<Self> {
        use std::os::fd::AsRawFd as _;
        use std::os::unix::fs::{FileTypeExt as _, OpenOptionsExt as _};
        let link = format!("/proc/thread-self/fd/{}", stream.as_raw_fd());
        let kind = std::fs::metadata(&link)?.file_type();
        if kind.is_socket() {
            return Ok(Self::Socket(stream));
        }
        if kind.is_file() {
            return Ok(Self::Regular(stream));
        }
        let master = std::fs::read_link(&link)?
            .file_name()
            .is_some_and(|name| name == "ptmx");
        if !(kind.is_fifo() || kind.is_char_device() && !master) {
            return Err(std::io::ErrorKind::Unsupported.into());
        }
        let own = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&link)?;
        Ok(Self::Reopened(own))
    }

    fn descriptor(&self) -> std::os::fd::BorrowedFd<'_> {
        use std::os::fd::AsFd as _;
        match self {
            Self::Socket(stream) | Self::Regular(stream) => *stream,
            Self::Reopened(own) => own.as_fd(),
        }
    }

    fn attempt(&self, bytes: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Socket(stream) => sent(*stream, bytes),
            Self::Regular(_) | Self::Reopened(_) => pushed(self.descriptor(), bytes),
        }
    }
}

fn unhelped(stream: impl std::os::fd::AsFd, text: &str) -> std::io::Result<()> {
    let sink = Sink::of(stream.as_fd())?;
    drained(|rest| sink.attempt(rest), sink.descriptor(), text)
}

#[expect(
    clippy::disallowed_methods,
    reason = "kestrike-bind's entry point runs outside simulation, and the deadline bounds the wait for room"
)]
fn drained(
    mut attempt: impl FnMut(&[u8]) -> std::io::Result<usize>,
    sink: std::os::fd::BorrowedFd<'_>,
    text: &str,
) -> std::io::Result<()> {
    let until = std::time::Instant::now() + PATIENCE;
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
        match attempt(rest) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(taken) => rest = &rest[taken..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                let left = until.saturating_duration_since(std::time::Instant::now());
                let wait = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
                if wait == 0 {
                    return Err(std::io::ErrorKind::TimedOut.into());
                }
                match room(sink, wait) {
                    Ok(true) => {}
                    Ok(false) => return Err(std::io::ErrorKind::TimedOut.into()),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

enum Asked {
    Devices(Arguments),
    MoveKept(PathBuf),
}

fn arguments(mut args: impl Iterator<Item = OsString>) -> Result<Asked, ExitCode> {
    let (mut volume, mut eni, mut manifest) = (None, None, None::<PathBuf>);
    let mut identity = None;
    let (mut kind, mut serial) = (None::<DeviceKind>, None::<String>);
    let (mut peers, mut release, mut allow_no_iommu) = (Vec::<Ipv4Addr>::new(), false, false);
    let mut move_kept = false;
    let mut earlier_boot = false;
    let mut detached = false;
    let mut state_dir = None::<PathBuf>;
    let mut owner_file = None::<PathBuf>;
    let mut others = Vec::new();
    while let Some(arg) = args.next() {
        let Some(name) = arg.to_str() else {
            return Err(usage(&format!("unknown argument {}", arg.display())));
        };
        let mut value = || {
            args.next()
                .ok_or_else(|| usage(&format!("{name} needs a value")))
        };
        let needs = |what: &str| usage(&format!("{name} needs {what}"));
        // A textual value must be UTF-8 and match `grammar`; `what` names it.
        let mut text = |grammar: fn(&str) -> bool, what: &str| {
            let text = value()?
                .into_string()
                .map_err(|_| usage(&format!("{name} needs UTF-8")))?;
            if grammar(&text) {
                Ok(text)
            } else {
                Err(needs(what))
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
            "--record" => once(identity.is_some())
                .and_then(|()| text(|_| true, "an identity"))
                .and_then(|v| {
                    RecordIdentity::parse(&v)
                        .map(|parsed| identity = Some(Box::new(parsed)))
                        .ok_or_else(|| {
                            needs(
                                "nvme.volume=<id>,nvme.bdf=<address>,eni.id=<id>, each value as \
                                 the record printed it at the read on which the release was \
                                 approved, with the first two or the last left out where the \
                                 record holds no such device",
                            )
                        })
                }),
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
                .and_then(|v| stated_path(name, v))
                .map(|v| manifest = Some(v)),
            "--state-dir" => once(state_dir.is_some())
                .and_then(|()| value())
                .and_then(|v| stated_path(name, v))
                .map(|v| state_dir = Some(v)),
            "--owner-file" => once(owner_file.is_some())
                .and_then(|()| value())
                .and_then(|v| stated_path(name, v))
                .map(|v| owner_file = Some(v)),
            "--other-state-dir" => value().map(|v| others.push(PathBuf::from(v))),
            "--release" => {
                release = true;
                Ok(())
            }
            "--move-kept" => {
                move_kept = true;
                Ok(())
            }
            "--allow-no-iommu" => {
                allow_no_iommu = true;
                Ok(())
            }
            "--earlier-boot" => {
                earlier_boot = true;
                Ok(())
            }
            "--detached" => {
                detached = true;
                Ok(())
            }
            "--help" | "-h" => return Err(help()),
            other => Err(usage(&format!("unknown argument {other}"))),
        };
        parsed?;
    }
    let stated = kind.is_some() || serial.is_some();
    let given = Given {
        release,
        move_kept,
        state_dir: state_dir.is_some(),
        others: !others.is_empty(),
        volume: volume.is_some(),
        record: identity.is_some(),
        eni: eni.is_some(),
        peers: !peers.is_empty(),
        manifest: manifest.is_some(),
        allow_no_iommu,
        earlier_boot,
        kind: kind.is_some(),
        serial: serial.is_some(),
        detached,
        owner_file: owner_file.is_some(),
    };
    if let Some(slip) = choose_one(&given) {
        let code = usage("choose one action");
        explain(Some(slip));
        return Err(code);
    }
    if let (true, Some(state_dir)) = (move_kept, &state_dir) {
        return Ok(Asked::MoveKept(state_dir.clone()));
    }
    let state_dir = state_dir.unwrap_or_else(|| PathBuf::from("/run/kestrike"));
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
    Ok(Asked::Devices(Arguments {
        action,
        volume,
        identity,
        detached,
        kind,
        serial,
        eni,
        peers,
        allow_no_iommu,
        earlier_boot,
        owner_file,
        state_dir,
        others,
    }))
}

fn paired<P>(place: Option<P>, file: Option<&Path>) -> Result<Option<(P, &Path)>, String> {
    match (place, file) {
        (None, None) => Ok(None),
        (Some(place), Some(file)) => Ok(Some((place, file))),
        (Some(_), None) => Err(
            "the bind of one owner of a shared drive takes --owner-file <file>, the configuration of the \
             drive's owners, and judges the host for all of them by it"
                .to_owned(),
        ),
        (None, Some(_)) => Err(
            "--owner-file goes with a --state-dir owner.<k>, <k> from 0 to 7, directly below the state \
             directory of a bound drive"
                .to_owned(),
        ),
    }
}

fn owners_fit(host: &Host, arguments: &Arguments) -> Result<(), String> {
    let state_dir = std::fs::canonicalize(&arguments.state_dir);
    let state_dir = state_dir.map_err(|error| {
        let state_dir = escaped_path(&arguments.state_dir);
        format!("the state directory {state_dir}: {error}")
    })?;
    let place = drive_above(&state_dir).map_err(|error| {
        let state_dir = escaped_path(&state_dir);
        format!("the record above {state_dir} did not read: {error:?}")
    })?;
    let Some((place, file)) = paired(place, arguments.owner_file.as_deref())? else {
        return Ok(());
    };
    let config = Config::load(file).map_err(|refused| {
        let file = escaped_path(file);
        format!("the configuration {file} is refused: {refused:?}")
    })?;
    fits(
        host,
        Path::new(DEVICE_LOCKS),
        &config,
        &place,
        recovery_cpus()?,
    )
}

fn stated_path(name: &str, value: OsString) -> Result<PathBuf, ExitCode> {
    match value.is_empty() {
        true => Err(usage(&format!("{name} needs a path"))),
        false => Ok(value.into()),
    }
}

fn answers_alone(words: &[OsString]) -> bool {
    let asked = |word: &OsString| {
        ["--help", "-h", "--version", "-V"]
            .iter()
            .any(|answer| word == *answer)
    };
    words.first().is_some_and(|first| first == "--earlier-boot") && words.iter().any(asked)
}

fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    if answers_alone(&words) {
        return usage("--earlier-boot takes no --help and no --version");
    }
    if version::asked(&words) {
        return ExitCode::from(version::answer("kestrike-bind", REVISION, &FORMATS));
    }
    let mut args = words.into_iter().peekable();
    // The word `format-set` stands as the first argument; every other command line goes unchanged to the
    // parser.
    match args.peek().and_then(|word| word.to_str()) {
        Some("format-set") => {
            args.next();
            match args.next() {
                None => ExitCode::from(kestrike::failover::rollout::print::word("kestrike-bind")),
                Some(_) => usage("format-set takes no argument"),
            }
        }
        _ => bound(args),
    }
}

/// Hands `args`, the command line behind the program's name, unchanged to the parser and runs what it asks.
fn bound(args: impl Iterator<Item = OsString>) -> ExitCode {
    let arguments = match arguments(args) {
        Ok(Asked::Devices(arguments)) => arguments,
        Ok(Asked::MoveKept(state_dir)) => return ExitCode::from(moved_kept(&state_dir)),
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
    if let Err((line, slip)) = state_dir_ready(&arguments, 0) {
        eprintln!("kestrike-bind: {line}");
        explain(slip);
        return ExitCode::FAILURE;
    }
    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: arguments.state_dir.clone(),
    };
    let mut approved = None;
    let mut classes = EniClasses::default();
    let mut asked = Vec::new();
    let (result, kept) = match &arguments.action {
        Action::Release => {
            outlast_signals();
            released_line(&binder, &arguments)
        }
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
            let refused =
                (manifest.modules.iter()).find_map(|module| module_refusal(&module.file, 0));
            if let Some((first, slip)) = refused {
                eprintln!("{first}");
                explain(Some(slip));
                return ExitCode::FAILURE;
            }
            if let Err(refused) = owners_fit(&binder.host, &arguments) {
                eprintln!("kestrike-bind: owners: {}", printable(&refused));
                return ExitCode::FAILURE;
            }
            let metadata = match session(arguments.eni.as_deref(), || Imds::connect(TOKEN_TTL)) {
                Ok(metadata) => metadata,
                Err(error) => {
                    eprintln!("kestrike-bind: instance metadata: {error}");
                    return ExitCode::from(metadata_status(&error));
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
            outlast_signals();
            if arguments.earlier_boot {
                let (bound, kept, read, again) = binder.bind_earlier(&request);
                classes = read;
                asked = again;
                (bound.map(rebound), kept)
            } else {
                let (bound, kept, read, again) = binder.bind_listed(&request);
                classes = read;
                asked = again;
                (bound.map(|mappings| format!("bound {mappings:?}")), kept)
            }
        }
    };
    let report = located(&kept, &arguments.state_dir);
    let approved = approved.as_ref();
    ExitCode::from(reported(
        result, report, asked, &arguments, approved, &classes,
    ))
}

const GO: u8 = 0;
const STOP: u8 = 1;
const USAGE: u8 = 2;
const AGAIN: u8 = 75;

fn exit_status(result: &Result<String, BindError>, arguments: &Arguments) -> u8 {
    let release = matches!(arguments.action, Action::Release);
    match result {
        Ok(_) => GO,
        Err(BindError::Lock(held)) if !release && held.kind() == io::ErrorKind::WouldBlock => AGAIN,
        Err(BindError::Identity(
            IdentityError::NotFound
            | IdentityError::Namespaces(0)
            | IdentityError::Unverifiable("rings-listing" | "processes-listing"),
        )) if arguments.earlier_boot => AGAIN,
        Err(BindError::EarlierKept { error, .. } | BindError::Lock(error))
            if arguments.earlier_boot && unwritable(error) =>
        {
            AGAIN
        }
        Err(_) => STOP,
    }
}

fn metadata_status(error: &io::Error) -> u8 {
    use io::ErrorKind::{
        ConnectionRefused, HostUnreachable, NetworkDown, NetworkUnreachable, TimedOut,
    };
    match error.kind() {
        TimedOut | ConnectionRefused | HostUnreachable | NetworkUnreachable | NetworkDown => AGAIN,
        _ => STOP,
    }
}

const STOPPED: u8 = 3;

fn moved_kept(state_dir: &Path) -> u8 {
    if [libc::SIGXFSZ, libc::SIGTTOU]
        .into_iter()
        .any(|signal| ignored(signal).is_err())
    {
        return 1;
    }
    let said = |stream: Stream, text: String| handed(vec![(stream, text)]);
    let mut told = |line: String| {
        let _ = helped(move || Stream::Output.written(&format!("{line}\n")));
    };
    match move_kept(state_dir, &mut told) {
        Ok(moved) => {
            said(
                Stream::Output,
                format!("move-kept: {moved} moved; {} synced\n", escaped(state_dir)),
            );
            0
        }
        Err(Unmoved::Refused(causes)) => {
            let mut lines: String = causes
                .iter()
                .map(|cause| format!("kestrike-bind: {cause}\n"))
                .collect();
            lines.push_str("kestrike-bind: move-kept: refused, nothing moved\n");
            said(Stream::Errors, lines);
            1
        }
        Err(Unmoved::Stopped(moved, cause)) => {
            said(
                Stream::Errors,
                format!(
                    "kestrike-bind: {cause}\nkestrike-bind: move-kept: stopped after {moved} renames with its directory syncs incomplete\n"
                ),
            );
            STOPPED
        }
    }
}

fn session<S>(eni: Option<&str>, open: impl FnOnce() -> io::Result<S>) -> io::Result<Option<S>> {
    eni.map(|_| open()).transpose()
}

fn reported(
    result: Result<String, BindError>,
    kept: impl IntoIterator<Item = impl std::fmt::Display>,
    asked: Vec<&'static str>,
    arguments: &Arguments,
    approved: Option<&WcManifest>,
    classes: &EniClasses,
) -> u8 {
    let status = exit_status(&result, arguments);
    let outcome = match result {
        Ok(verdict) => Ok(verdict),
        Err(ref error) => Err(Refusal {
            error,
            slip: bind_slip(error, arguments, approved, classes),
        }),
    };
    ended(outcome, kept, asked, one_pipe);
    status
}

/// Every release of the tool passes through `released_line`. A release that names the identity of its record is
/// [`Binder::release_identified`], and one that names a volume is
/// [`Binder::release_expecting`]: it compares the volume with the record's or refuses, and a state directory
/// that holds no record is the refusal of its read. A release that names none is [`Binder::release_found`],
/// which answers `None` for such a directory, and that answer is the line `nothing to release`.
fn released_line(
    binder: &Binder<SysfsKernel>,
    arguments: &Arguments,
) -> (Result<String, BindError>, Vec<KeptStaging>) {
    if let Some(identity) = &arguments.identity {
        let (released, kept) = binder.release_identified(&arguments.others, identity);
        return (released.map(verdict), kept);
    }
    if let Some(volume) = &arguments.volume {
        let (released, kept) =
            binder.release_expecting(&arguments.others, volume, arguments.detached);
        return (released.map(verdict), kept);
    }
    let (found, kept) = binder.release_found(&arguments.others);
    let line = found.map(|found| match found {
        Some(released) => verdict(released),
        None => format!(
            "nothing to release: the state directory {} holds no mappings record",
            escaped(&arguments.state_dir)
        ),
    });
    (line, kept)
}

fn verdict(released: Released) -> String {
    match released {
        Released::Restored => "released".to_owned(),
        Released::Skipped { left } => {
            let line = |left: &Left| {
                let function = match left.eni {
                    true => "network interface",
                    false => "controller",
                };
                let taken = match left.taken {
                    true => " and whose address another PCI function holds",
                    false => "",
                };
                let bdf = &left.bdf;
                format!(
                    "skipped the {function} {bdf}, whose PCI function has left the host{taken}, and removed the record"
                )
            };
            left.iter().map(line).collect::<Vec<_>>().join("\n")
        }
        Released::Cleared { boot } => format!("cleared the record of the earlier boot {boot}"),
    }
}

fn rebound((boot, mappings): Rebound) -> String {
    let cleared = verdict(Released::Cleared { boot });
    format!("{cleared}\nbound {mappings:?}")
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
    use kestrike::bind::{DeviceState, LockOwnerRefusal, Mappings, NamesRefusal};

    const VOLUME: &str = "vol-0123456789abcdef0";

    #[test]
    fn a_bind_that_names_no_eni_opens_no_metadata_session() {
        let opened = std::cell::Cell::new(0);
        let open = || {
            opened.set(opened.get() + 1);
            Ok::<_, io::Error>("session")
        };
        assert_eq!(
            (session(None, open).unwrap(), opened.get()),
            (None, 0),
            "a bind of a volume alone: (its session, sessions opened)"
        );
        assert_eq!(
            (
                session(Some("eni-0123456789abcdef0"), open).unwrap(),
                opened.get()
            ),
            (Some("session"), 1),
            "a bind that names an ENI: (its session, sessions opened)"
        );
        let refused = session(Some("eni-0123456789abcdef0"), || {
            Err::<(), _>(io::ErrorKind::TimedOut.into())
        });
        assert_eq!(
            refused.unwrap_err().kind(),
            io::ErrorKind::TimedOut,
            "a refused session is the bind's refusal"
        );
    }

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
            let parsed = devices(args.map(OsString::from)).expect("premise: a valid request");
            assert_eq!(parsed.device(), Some(expected), "{extra:?}");
        }
    }

    const MANIFEST: &str = "/etc/kestrike/wc.manifest";
    const STATE: &str = "/run/kb";

    fn devices(args: impl Iterator<Item = OsString>) -> Result<Arguments, ExitCode> {
        arguments(args).map(|asked| match asked {
            Asked::Devices(arguments) => arguments,
            Asked::MoveKept(_) => panic!("premise: the words of a bind or a release"),
        })
    }
    const UNIT: &str = include_str!("../../kestrike-bind.service");
    const UNIT_VARIABLES: [&str; 7] = [
        "KESTRIKE_BIND_STATE_DIR",
        "KESTRIKE_BIND_WC_MANIFEST",
        "KESTRIKE_BIND_VOLUME",
        "KESTRIKE_BIND_KIND",
        "KESTRIKE_BIND_SERIAL",
        "KESTRIKE_BIND_ENI",
        "KESTRIKE_BIND_OPTIONS",
    ];

    fn unit_settings(unit: &str) -> Result<Vec<(&str, &str, &str)>, String> {
        let mut section = None;
        let mut settings = Vec::new();
        for line in unit.lines().map(str::trim_start) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let header = line.strip_prefix('[').and_then(|l| l.strip_suffix(']'));
            match (header, section, line.split_once('=')) {
                (Some(name), ..) => section = Some(name),
                (None, Some(section), Some((key, value))) => {
                    settings.push((section, key.trim_end(), value));
                }
                _ => return Err(format!("the line {line:?} is no section and no setting")),
            }
        }
        Ok(settings)
    }

    fn unit_setting<'u>(unit: &'u str, section: &str, key: &str) -> Result<&'u str, String> {
        let settings = unit_settings(unit)?;
        let mut values = (settings.iter())
            .filter(|(_, named, _)| *named == key)
            .map(|(within, _, value)| (*within, *value));
        match (values.next(), values.next()) {
            (Some((within, value)), None) if within == section => Ok(value),
            (Some((within, _)), None) => Err(format!("{key} stands under [{within}]")),
            (None, _) => Err(format!("the unit holds no {key}")),
            (Some(_), Some(_)) => Err(format!("the unit holds {key} twice")),
        }
    }

    fn seconds(unit: &str, section: &str, key: &str) -> Result<u64, String> {
        let value = unit_setting(unit, section, key)?;
        let plain = !value.is_empty() && value.bytes().all(|digit| digit.is_ascii_digit());
        (plain.then(|| value.parse().ok()).flatten())
            .ok_or(format!("{key}={value} is no count of seconds"))
    }

    fn unit_words(command: &str, environment: &[(&str, &str)]) -> Result<Vec<String>, String> {
        let held = |name: &str| {
            let value = (environment.iter())
                .find(|(named, _)| *named == name)
                .map(|(_, value)| *value)
                .ok_or(format!(
                    "the command names {name}, which the environment lacks"
                ))?;
            match value.contains(['"', '\'', '\\']) {
                true => Err(format!(
                    "{name} holds a quote or a backslash, which the service manager takes out"
                )),
                false => Ok(value),
            }
        };
        let mut words = Vec::new();
        for word in command.split_whitespace() {
            let braced = word.strip_prefix("${").and_then(|w| w.strip_suffix('}'));
            match (braced, word.strip_prefix('$')) {
                (Some(name), _) => words.push(held(name)?.to_owned()),
                (None, Some(name)) => {
                    words.extend(held(name)?.split_whitespace().map(str::to_owned));
                }
                (None, None) if word.contains('$') => {
                    return Err(format!("{word} holds a variable inside a word"));
                }
                (None, None) => words.push(word.to_owned()),
            }
        }
        Ok(words)
    }

    fn unit_request(unit: &str, environment: &[(&str, &str)]) -> Result<Arguments, String> {
        let command = unit_setting(unit, "Service", "ExecStart")?;
        let words = unit_words(command, environment)?;
        let (program, words) = words.split_first().ok_or("ExecStart holds no word")?;
        if program != "/usr/local/bin/kestrike-bind" {
            return Err(format!("ExecStart starts {program}"));
        }
        devices(words.iter().map(OsString::from))
            .map_err(|_| format!("the parser refuses {words:?}"))
    }

    const UNIT_ENI: &str = "eni-0123456789abcdef0";

    fn unit_environment<'e>(
        kind: &'e str,
        serial: &'e str,
        eni: &'e str,
        options: &'e str,
    ) -> [(&'e str, &'e str); 7] {
        let values = [
            "/var/lib/kestrike/owner one",
            MANIFEST,
            VOLUME,
            kind,
            serial,
            eni,
            options,
        ];
        std::array::from_fn(|at| (UNIT_VARIABLES[at], values[at]))
    }

    #[test]
    fn the_bind_unit_s_command_parses_as_a_bind_over_an_earlier_record_for_each_kind() {
        let eni = "--eni eni-0123456789abcdef0 --peer 10.0.1.9 --peer 10.0.2.7";
        let peers = vec![Ipv4Addr::new(10, 0, 1, 9), Ipv4Addr::new(10, 0, 2, 7)];
        let options = "--other-state-dir /var/lib/kestrike/other --allow-no-iommu";
        let other = vec![PathBuf::from("/var/lib/kestrike/other")];
        type Parsed<'p> = (
            Option<&'p str>,
            Option<&'p str>,
            Vec<Ipv4Addr>,
            Vec<PathBuf>,
            bool,
        );
        type Given<'g> = (&'g str, &'g str, &'g str, &'g str);
        let cases: [(Given<'_>, DeviceKind, Parsed<'_>); 3] = [
            (
                ("ebs", "", "", ""),
                DeviceKind::Ebs,
                (None, None, Vec::new(), Vec::new(), false),
            ),
            (
                ("nvme", "--serial AWS1F2E3D4C5B6A7980", eni, options),
                DeviceKind::Nvme,
                (
                    Some("AWS1F2E3D4C5B6A7980"),
                    Some(UNIT_ENI),
                    peers.clone(),
                    other,
                    true,
                ),
            ),
            (
                ("hdd", "", eni, ""),
                DeviceKind::Hdd,
                (None, Some(UNIT_ENI), peers, Vec::new(), false),
            ),
        ];
        for ((kind, serial, eni, options), parsed, expected) in cases {
            let environment = unit_environment(kind, serial, eni, options);
            let request = unit_request(UNIT, &environment).expect(kind);
            assert!(request.earlier_boot, "{kind}");
            assert_eq!(request.manifest(), Some(Path::new(MANIFEST)), "{kind}");
            assert_eq!(
                (request.state_dir.as_path(), request.volume.as_deref()),
                (Path::new("/var/lib/kestrike/owner one"), Some(VOLUME)),
                "{kind}"
            );
            assert_eq!(request.kind, Some(parsed), "{kind}");
            let got: Parsed<'_> = (
                request.serial.as_deref(),
                request.eni.as_deref(),
                request.peers.clone(),
                request.others.clone(),
                request.allow_no_iommu,
            );
            assert_eq!(got, expected, "{kind}");
        }
        for braced in &UNIT_VARIABLES[..4] {
            let unset =
                unit_environment("ebs", "", "", "").map(|(name, value)| match name == *braced {
                    true => (name, ""),
                    false => (name, value),
                });
            assert!(unit_request(UNIT, &unset).is_err(), "{braced}");
        }
        let split = UNIT.replace("${KESTRIKE_BIND_STATE_DIR}", "$KESTRIKE_BIND_STATE_DIR");
        let environment = unit_environment("ebs", "", "", "");
        assert!(unit_request(&split, &environment).is_err());
    }

    #[test]
    fn the_bind_unit_s_values_hold_no_quote_no_backslash_and_no_space_inside_a_word_of_the_last_three()
     {
        let rewritten = [
            ("", "--serial AB\"CD", "", ""),
            ("", "--serial 'AB CD'", "", ""),
            ("", "", "", "--other-state-dir /var/lib/kestrike/it's"),
            ("", "", "", "--other-state-dir /var/lib/kestrike/a\\b"),
            ("/var/lib/kestrike/it's", "", "", ""),
        ];
        for (state, serial, eni, options) in rewritten {
            let environment =
                unit_environment("nvme", serial, eni, options).map(|(name, value)| {
                    match name == UNIT_VARIABLES[0] && !state.is_empty() {
                        true => (name, state),
                        false => (name, value),
                    }
                });
            let refused = unit_request(UNIT, &environment).err();
            assert!(
                refused
                    .as_deref()
                    .is_some_and(|slip| slip.contains("a quote or a backslash")),
                "{environment:?}: {refused:?}"
            );
        }
        let spaced = unit_environment(
            "ebs",
            "",
            "",
            "--other-state-dir /var/lib/kestrike/other one",
        );
        let refused = unit_request(UNIT, &spaced).err();
        assert!(
            refused
                .as_deref()
                .is_some_and(|slip| slip.contains("the parser refuses")),
            "a path with a space in the options splits into two words: {refused:?}"
        );
    }

    #[test]
    fn the_bind_runbook_s_environment_file_names_the_unit_s_seven_variables_in_the_unit_s_order() {
        let runbook = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/runbooks/failover/RB-bind-volume.md"
        );
        let runbook = std::fs::read_to_string(runbook).expect("premise: the bind runbook");
        let (_, install) = runbook
            .split_once("Write `/etc/kestrike/bind.env`")
            .expect("premise: the install's item on the environment file");
        let (_, block) = install
            .split_once("```text\n")
            .expect("premise: the file's block");
        let (block, _) = block.split_once("```").expect("premise: the block's end");
        let names: Vec<&str> = (block.lines().map(str::trim))
            .filter(|line| !line.is_empty())
            .map(|line| line.split_once('=').map_or(line, |(name, _)| name))
            .collect();
        assert_eq!(names, UNIT_VARIABLES);
    }

    #[test]
    fn the_bind_unit_s_command_and_header_name_the_same_seven_variables() {
        let command = unit_setting(UNIT, "Service", "ExecStart").unwrap();
        let named = |text: &str| -> Vec<&str> {
            (UNIT_VARIABLES.into_iter())
                .filter(|name| text.contains(name))
                .collect()
        };
        let header: String = (UNIT.lines().take_while(|line| *line != "[Unit]"))
            .filter(|line| line.starts_with('#'))
            .collect();
        assert_eq!(
            (named(command), named(&header)),
            (UNIT_VARIABLES.to_vec(), UNIT_VARIABLES.to_vec())
        );
        assert_eq!(command.matches('$').count(), UNIT_VARIABLES.len());
    }

    #[test]
    fn the_bind_unit_runs_one_bind_command_and_no_release() {
        let settings = unit_settings(UNIT).unwrap();
        let commands: Vec<(&str, &str)> = (settings.iter())
            .filter(|(_, key, _)| key.starts_with("Exec"))
            .map(|(_, key, value)| (*key, *value))
            .collect();
        let [("ExecStart", command)] = commands[..] else {
            panic!("the unit holds other commands than one ExecStart: {commands:?}");
        };
        let words: Vec<&str> = command.split_whitespace().collect();
        assert!(words.contains(&"--earlier-boot"), "{command}");
        assert!(!words.contains(&"--release"), "{command}");
        for (section, key, value) in [
            ("Service", "Type", "oneshot"),
            ("Service", "RemainAfterExit", "yes"),
            ("Unit", "RefuseManualStop", "yes"),
            ("Install", "WantedBy", "multi-user.target"),
        ] {
            assert_eq!(unit_setting(UNIT, section, key), Ok(value));
        }
    }

    #[test]
    fn the_bind_unit_starts_behind_its_mounts_its_modules_and_the_network() {
        let words = |key| -> Vec<&str> {
            let value = unit_setting(UNIT, "Unit", key).unwrap();
            value.split_whitespace().collect()
        };
        assert_eq!(
            words("RequiresMountsFor"),
            ["/var/lib/kestrike", "/etc/kestrike"]
        );
        let environment = unit_setting(UNIT, "Service", "EnvironmentFile").unwrap();
        assert_eq!(
            Path::new(environment).parent(),
            Some(Path::new("/etc/kestrike"))
        );
        let after = words("After");
        for unit in ["systemd-modules-load.service", "network-online.target"] {
            assert!(after.contains(&unit), "After= lacks {unit}: {after:?}");
        }
        assert_eq!(words("Wants"), ["network-online.target"]);
    }

    fn bounded_starts(unit: &str) -> Result<u64, String> {
        let interval = unit_setting(unit, "Unit", "StartLimitIntervalSec")?;
        if interval != "infinity" {
            return Err(format!(
                "StartLimitIntervalSec={interval} ends, and the count of starts with it"
            ));
        }
        for key in ["TimeoutStartSec", "TimeoutStopSec"] {
            if seconds(unit, "Service", key)? == 0 {
                return Err(format!("{key}=0 sets no bound"));
            }
        }
        match unit_setting(unit, "Service", "SendSIGKILL") {
            Ok("yes") => {}
            Err(absent) if absent == "the unit holds no SendSIGKILL" => {}
            kill => {
                return Err(format!(
                    "SendSIGKILL reads {kill:?}, and a run ends by that kill"
                ));
            }
        }
        seconds(unit, "Service", "RestartSec")?;
        seconds(unit, "Unit", "StartLimitBurst")
    }

    #[test]
    fn the_bind_unit_admits_four_starts_in_all_and_bounds_each_run() {
        assert_eq!(bounded_starts(UNIT), Ok(4));
        assert_eq!(unit_setting(UNIT, "Service", "Restart"), Ok("on-failure"));
        let twice = UNIT.replace(
            "RestartSec=60\n",
            "RestartSec=60\n RestartPreventExitStatus = 1\n",
        );
        assert_ne!(twice, UNIT);
        assert_eq!(
            unit_setting(&twice, "Service", "RestartPreventExitStatus"),
            Err("the unit holds RestartPreventExitStatus twice".to_owned())
        );
        assert_eq!(
            unit_setting(UNIT, "Service", "SuccessExitStatus"),
            Err("the unit holds no SuccessExitStatus".to_owned())
        );
        let ending = UNIT.replace(
            "StartLimitIntervalSec=infinity",
            "StartLimitIntervalSec=8000",
        );
        assert_ne!(ending, UNIT);
        assert!(bounded_starts(&ending).is_err());
        let moved = UNIT
            .replace("StartLimitBurst=4\n", "")
            .replace("RestartSec=60\n", "RestartSec=60\nStartLimitBurst=4\n");
        assert_ne!(moved, UNIT);
        assert!(bounded_starts(&moved).is_err());
        let unkilled = UNIT.replace("TimeoutStopSec=90\n", "TimeoutStopSec=90\nSendSIGKILL=no\n");
        assert_ne!(unkilled, UNIT);
        assert!(bounded_starts(&unkilled).is_err());
        for bound in ["TimeoutStartSec=1800", "TimeoutStopSec=90"] {
            let (name, _) = bound.split_once('=').unwrap();
            for unbounded in ["infinity", "0"] {
                let changed = UNIT.replace(bound, &format!("{name}={unbounded}"));
                assert_ne!(changed, UNIT);
                assert!(bounded_starts(&changed).is_err(), "{name}={unbounded}");
            }
            let absent = UNIT.replace(&format!("{bound}\n"), "");
            assert!(bounded_starts(&absent).is_err(), "{name}");
        }
    }

    fn help_statuses(help: &str) -> Vec<(u8, &str)> {
        help.lines()
            .filter_map(|line| {
                let mut cells = line.strip_prefix("| ")?.split(" | ");
                Some((cells.next()?.parse().ok()?, cells.next()?))
            })
            .collect()
    }

    const CPU_REFUSED: u8 = 126;

    fn restarts_follow(unit: &str, table: &[(u8, &str)]) -> Result<(), String> {
        let restart = unit_setting(unit, "Service", "Restart")?;
        if restart != "on-failure" {
            return Err(format!("Restart={restart} starts the unit by another rule"));
        }
        for key in ["RestartForceExitStatus", "SuccessExitStatus"] {
            if unit_setting(unit, "Service", key) != Err(format!("the unit holds no {key}")) {
                return Err(format!("the unit holds {key}"));
            }
        }
        let mut held = Vec::new();
        for word in unit_setting(unit, "Service", "RestartPreventExitStatus")?.split_whitespace() {
            let status: u8 = (word.parse())
                .map_err(|_| format!("RestartPreventExitStatus holds {word:?}, no exit status"))?;
            held.push(status);
        }
        for &(status, kind) in table {
            match (kind, status, held.contains(&status)) {
                ("go", 0, false) | ("again", 1.., false) => {}
                ("go" | "again", ..) => {
                    return Err(format!(
                        "status {status} of kind {kind} is held back or is no status of that kind"
                    ));
                }
                (_, 1.., true) => {}
                _ => {
                    return Err(format!(
                        "the unit starts again behind status {status} of kind {kind}"
                    ));
                }
            }
        }
        let retries = table.iter().filter(|(_, kind)| *kind == "again").count();
        if retries != 1 {
            return Err(format!("the table holds {retries} statuses of kind again"));
        }
        held.retain(|status| !table.iter().any(|(listed, _)| listed == status));
        match held == [CPU_REFUSED] {
            true => Ok(()),
            false => Err(format!(
                "beside the table's statuses the unit holds back {held:?}"
            )),
        }
    }

    #[test]
    fn the_bind_unit_starts_again_behind_the_help_s_status_of_a_retry_alone() {
        let table = help_statuses(HELP);
        assert_eq!(restarts_follow(UNIT, &table), Ok(()));
        assert_eq!(
            unit_setting(UNIT, "Service", "RestartPreventExitStatus"),
            Ok("1 2 126"),
            "the table's statuses of a stop and of a refused command line, and the CPU check's"
        );
        let changed = |from: &str, to: &str| {
            let unit = UNIT.replace(from, to);
            assert_ne!(unit, UNIT, "{from}");
            restarts_follow(&unit, &table)
        };
        let held = "RestartPreventExitStatus=1 2 126";
        assert_eq!(
            changed(held, "RestartPreventExitStatus=2 126"),
            Err("the unit starts again behind status 1 of kind stop".to_owned()),
            "a unit that starts a refused bind again"
        );
        assert_eq!(
            changed(held, "RestartPreventExitStatus=1 2 75 126"),
            Err("status 75 of kind again is held back or is no status of that kind".to_owned())
        );
        assert_eq!(
            changed(held, "RestartPreventExitStatus=1 2 3 126"),
            Err("beside the table's statuses the unit holds back [3, 126]".to_owned())
        );
        assert_eq!(
            changed(held, "RestartPreventExitStatus=1 2"),
            Err("beside the table's statuses the unit holds back []".to_owned())
        );
        assert_eq!(
            changed("Restart=on-failure", "Restart=always"),
            Err("Restart=always starts the unit by another rule".to_owned())
        );
        assert_eq!(
            changed(
                held,
                "RestartPreventExitStatus=1 2 126\nRestartForceExitStatus=1"
            ),
            Err("the unit holds RestartForceExitStatus".to_owned())
        );
        let with = |status: u8, kind: &'static str| {
            let mut later = table.clone();
            later.push((status, kind));
            restarts_follow(UNIT, &later)
        };
        assert_eq!(
            with(3, "stopped"),
            Err("the unit starts again behind status 3 of kind stopped".to_owned()),
            "a status that the table gains later, which the unit does not hold back"
        );
        assert_eq!(
            with(76, "again"),
            Err("the table holds 2 statuses of kind again".to_owned())
        );
        assert_eq!(
            with(1, "again"),
            Err("status 1 of kind again is held back or is no status of that kind".to_owned())
        );
    }

    #[test]
    fn earlier_boot_is_a_word_of_a_bind_that_a_release_refuses_by_name() {
        assert!(bind_request(&["--earlier-boot"]).earlier_boot);
        assert!(!bind_request(&[]).earlier_boot);
        let given = Given {
            release: true,
            earlier_boot: true,
            ..Given::default()
        };
        let slip = choose_one(&given).expect("a release with the word chooses no one action");
        assert_eq!(
            (slip.cause.as_str(), slip.remedy.as_str()),
            (
                "--release came with --earlier-boot, an option of a bind",
                "drop --earlier-boot from the release, or drop --release to bind"
            )
        );
        let words = ["--release", "--earlier-boot"].map(OsString::from);
        assert!(arguments(words.into_iter()).is_err());
    }

    #[test]
    fn detached_is_a_word_of_a_release_that_names_a_volume_and_each_other_request_refuses_it() {
        assert!(release_request(&["--volume", VOLUME, "--detached"]).detached);
        assert!(!release_request(&["--volume", VOLUME]).detached);
        let slips = [
            (
                Given {
                    release: true,
                    detached: true,
                    ..Given::default()
                },
                "--detached came with no --volume",
                "give --volume the ID of the detached volume, or drop --detached",
            ),
            (
                Given {
                    volume: true,
                    manifest: true,
                    detached: true,
                    ..Given::default()
                },
                "--detached came with no --release",
                "give --detached with --release --volume <id> alone, or drop --detached",
            ),
            (
                Given {
                    move_kept: true,
                    state_dir: true,
                    detached: true,
                    ..Given::default()
                },
                "--move-kept came with --detached, which a bind or a release takes",
                "drop --detached from the move, or drop --move-kept",
            ),
        ];
        for (given, cause, remedy) in slips {
            let slip = choose_one(&given).expect("the request chooses no one action");
            assert_eq!((slip.cause.as_str(), slip.remedy.as_str()), (cause, remedy));
        }
        let refused: [&[&str]; 4] = [
            &["--release", "--detached"],
            &["--wc-manifest", MANIFEST, "--volume", VOLUME, "--detached"],
            &["--move-kept", "--state-dir", STATE, "--detached"],
            &[
                "--release",
                "--volume",
                VOLUME,
                "--detached",
                "--kind",
                "ebs",
            ],
        ];
        for words in refused {
            let read = arguments(words.iter().map(OsString::from));
            assert!(read.is_err(), "{words:?}");
        }
    }

    #[test]
    fn each_earlier_record_refusal_names_the_record_and_the_condition_it_fails() {
        let word = bind_request(&["--earlier-boot"]);
        let kept = "the record /run/kb/mappings in place";
        let this_boot = BindError::EarlierRecord(EarlierRecord::ThisBoot);
        assert_slip(
            &bind_lines(&this_boot, &word, None),
            "kestrike-bind: EarlierRecord(ThisBoot)",
            &[
                "the record /run/kb/mappings holds the boot ID that /proc/sys/kernel/random/boot_id reads",
                "--earlier-boot binds only over the record of an earlier boot of this instance",
            ],
            &[
                kept,
                "run no bind and no release on this refusal",
                "the bind of this boot stands, and nothing is due, only where no bind of this boot \
                 over this directory was killed, ended with no line of its own, or printed \
                 Unrestored or mappings failed, and the read of the record and its devices that \
                 RB-bind-volume gives shows each device on vfio-pci; otherwise escalate",
            ],
        );
        let devices = BindError::EarlierRecord(EarlierRecord::Devices);
        assert_slip(
            &bind_lines(&devices, &word, None),
            "kestrike-bind: EarlierRecord(Devices)",
            &[
                "the record /run/kb/mappings is of an earlier boot and names other devices than this command",
                "another serial than the one this bind looks up, which is the --serial or, with \
                 none, the volume ID's vol form, a controller whose serial comes from the other \
                 of those two sources, another ENI",
            ],
            &[
                kept,
                "escalate with this output",
                "left that binding's --serial out, or gave a --serial where that binding gave none, \
                 give that binding's options and no --serial it did not give",
            ],
        );
        let help = words(HELP);
        for stated in [
            "with the serial the bind looks up, which is the `--serial` or, where the command \
             gives none, the volume ID's `vol` form",
            "The recorded controller takes its serial from the command's source as well: a record \
             of a controller whose serial is stated admits a command with `--serial` alone, and \
             a record of one that reports the volume ID a command with none",
        ] {
            assert!(help.contains(stated), "the help lacks: {stated}");
        }
    }

    #[test]
    fn an_absent_record_carries_its_cause_under_earlier_boot_and_none_under_a_plain_bind() {
        let absent = || BindError::Mappings(MappingsError::Io(io::ErrorKind::NotFound.into()));
        let first = "kestrike-bind: Mappings(Io(Kind(NotFound))): entity not found";
        assert_slip(
            &bind_lines(&absent(), &bind_request(&["--earlier-boot"]), None),
            first,
            &["the state directory /run/kb holds no record named mappings"],
            &[
                "give --state-dir the directory the bind was made with; where that is the \
                 directory given, no record licenses a bind with --earlier-boot",
                "a reboot emptied it, and the bind is made without the option",
            ],
        );
        let released = bind_lines(&absent(), &release_request(&[]), None);
        assert!(
            released[2].ends_with("give --state-dir the directory the bind was made with"),
            "a release's remedy names no bind: {released:#?}"
        );
        assert_eq!(bind_lines(&absent(), &bind_request(&[]), None), [first]);
    }

    #[test]
    fn a_bind_over_an_earlier_record_prints_the_cleared_boot_ahead_of_its_bound_line() {
        let mappings = Mappings {
            instance: "i-0123456789abcdef0".into(),
            boot: "6f2a9a1c-0000-4000-8000-000000000002".into(),
            wc: approving(""),
            nvme: None,
            eni: None,
            marks: kestrike::bind::Marks::default(),
        };
        let earlier = "6f2a9a1c-0000-4000-8000-000000000000";
        let verdict = rebound((earlier.to_owned(), mappings.clone()));
        assert_eq!(
            verdict.split_once('\n'),
            Some((
                "cleared the record of the earlier boot 6f2a9a1c-0000-4000-8000-000000000000",
                format!("bound {mappings:?}").as_str()
            ))
        );
    }

    fn request(args: &[&str]) -> Arguments {
        devices(args.iter().map(OsString::from)).expect("premise: a valid request")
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

    fn already_bound(arguments: &Arguments) -> BindError {
        BindError::AlreadyBound {
            state_dir: arguments.state_dir.clone(),
            requested_volume: arguments.volume.clone(),
        }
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
        let release_one = Given {
            release: true,
            kind: true,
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
        let first = "kestrike-bind: choose one action; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu] [--earlier-boot] [--owner-file <file>]; or --release [--volume <id> [--detached] | --record <identity>]; or --move-kept with --state-dir <dir>; and optionally --state-dir <dir> and --other-state-dir <dir>...";
        let cases: [(&Given, &[&str], &[&str]); 6] = [
            (
                &release,
                &["--release came with --peer, --allow-no-iommu, options of a bind"],
                &["drop --peer, --allow-no-iommu from the release"],
            ),
            (
                &release_one,
                &["--release came with --kind, an option of a bind"],
                &["drop --kind from the release"],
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
            let lines = printed(first.to_owned(), choose_one(given));
            assert_slip(&lines, first, cause, remedy);
        }
        let alone = choose_one(&eni_alone).expect("a slip").cause;
        assert!(!alone.contains("--release"), "{alone}");
    }

    #[test]
    fn choose_one_action_refuses_exactly_the_requests_that_choose_no_one_action() {
        for bits in 0u16..1 << 15 {
            let on = |bit: u16| bits & (1 << bit) != 0;
            let given = Given {
                release: on(0),
                volume: on(1),
                eni: on(2),
                peers: on(3),
                manifest: on(4),
                allow_no_iommu: on(5),
                kind: on(6),
                serial: on(7),
                move_kept: on(8),
                state_dir: on(9),
                others: on(10),
                earlier_boot: on(11),
                detached: on(12),
                owner_file: on(13),
                record: on(14),
            };
            let binding = given.volume || given.eni;
            let bind_option = given.allow_no_iommu
                || given.manifest
                || given.peers
                || given.earlier_boot
                || given.owner_file;
            let stated = given.kind || given.serial;
            let released = given.release || given.detached || given.record;
            let alone = !(released || binding || bind_option || stated || given.others);
            let bind_only = given.eni
                || given.peers
                || given.manifest
                || given.allow_no_iommu
                || given.earlier_boot
                || given.kind
                || given.serial
                || given.owner_file;
            let refused = match given.move_kept {
                true => !(alone && given.state_dir),
                false => match given.release {
                    true => {
                        bind_only
                            || (given.detached && !given.volume)
                            || (given.record && (given.volume || given.detached))
                    }
                    false => {
                        !(given.volume || given.eni)
                            || given.eni != given.peers
                            || given.detached
                            || given.record
                            || (given.owner_file && !given.eni)
                    }
                },
            };
            let slip = choose_one(&given);
            assert_eq!(slip.is_some(), refused, "{bits:013b}");
            if let Some(slip) = slip {
                assert!(
                    !slip.cause.is_empty() && !slip.remedy.is_empty(),
                    "{bits:013b}"
                );
            }
        }
    }

    /// A release reads `--volume` as the volume it expects its record to name, in either form of the
    /// ID, and takes no other option of a bind beside it. Each refusal is the reader's: a value that
    /// is missing, outside the grammar or given twice, and each option that only a bind takes.
    #[test]
    fn a_release_reads_an_expected_volume_and_refuses_each_other_option_of_a_bind_beside_it() {
        for volume in [VOLUME, "vol0123456789abcdef0"] {
            let parsed = release_request(&["--volume", volume]);
            assert!(matches!(parsed.action, Action::Release), "{volume}");
            assert_eq!(parsed.volume.as_deref(), Some(volume));
        }
        assert_eq!(release_request(&[]).volume, None);
        let refused: [&[&str]; 8] = [
            &["--volume"],
            &["--volume", "volume-1"],
            &["--volume", VOLUME, "--volume", VOLUME],
            &["--volume", VOLUME, "--kind", "ebs"],
            &["--volume", VOLUME, "--serial", "AWS1"],
            &["--volume", VOLUME, "--allow-no-iommu"],
            &["--volume", VOLUME, "--earlier-boot"],
            &["--volume", VOLUME, "--wc-manifest", MANIFEST],
        ];
        for extra in refused {
            let words = [&["--release", "--state-dir", STATE][..], extra].concat();
            let read = arguments(words.iter().map(OsString::from));
            assert!(read.is_err(), "{extra:?}");
        }
    }

    fn refused_at(path: &str, fault: StateDirFault) -> io::Error {
        io::Error::from(StateDirRefusal::new(path.into(), fault))
    }

    const UNTRUSTED: &str = "kestrike-bind: /run must be root's or the owner's, writable by them alone, on a local file system type";

    #[test]
    fn a_refused_state_directory_names_the_path_and_the_check_it_failed() {
        let untrusted = |fault| {
            let error = refused_at("/run", StateDirFault::Untrusted(fault));
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            let first = format!("kestrike-bind: {error}");
            printed(first, state_dir_slip(Path::new(STATE), false, &error))
        };
        let fresh = "name a --state-dir that root alone owns and can write, and of mode 0700 where \
                     it exists, which the tool creates with mode 0700 where it is absent; for a \
                     volume that an owner attaches, name one outside /run and /var/run, as \
                     kestrike-bind --help states";
        let cases: [(PathFault, &[&str], &[&str]); 5] = [
            (
                PathFault::Owner(1000),
                &[
                    "/run, on the way to the state directory /run/kb,",
                    "owned by user 1000",
                ],
                &[fresh, "/run can hold entries user 1000 placed"],
            ),
            (
                PathFault::Overflow(65534),
                &[
                    "/run, on the way to the state directory /run/kb,",
                    "user 65534, the overflow user",
                ],
                &["root of the host's own user namespace", fresh],
            ),
            (
                PathFault::Writable(0o1777),
                &[
                    "/run, on the way to the state directory /run/kb,",
                    "write permission (mode 1777)",
                ],
                &[fresh, "/run can hold entries another user placed"],
            ),
            (
                PathFault::FileSystem(0x6969),
                &["/run", "a file system of type 0x6969", "tmpfs, ext2/3/4"],
                &[fresh],
            ),
            (
                PathFault::Unresolved,
                &["/run/kb", "at /run"],
                &["name the --state-dir"],
            ),
        ];
        for (fault, cause, remedy) in cases {
            let lines = untrusted(fault);
            assert_slip(&lines, UNTRUSTED, cause, remedy);
            assert!(
                !lines[2].contains("directory under /run"),
                "a soak refuses a state directory under /run: {lines:#?}"
            );
            for act in ["chown", "chmod"] {
                assert!(!lines[2].contains(act), "{act}: {lines:#?}");
            }
        }
        let own = refused_at(STATE, StateDirFault::Untrusted(PathFault::Owner(7)));
        let lines = printed(
            format!("kestrike-bind: {own}"),
            state_dir_slip(Path::new(STATE), false, &own),
        );
        assert!(
            lines[1].contains("the state directory /run/kb is owned by user 7"),
            "{lines:#?}"
        );

        let created = |path: &str, errno| {
            let made = StateDirFault::Create(io::Error::from_raw_os_error(errno));
            let error = refused_at(path, made);
            printed(
                format!("kestrike-bind: {error}"),
                state_dir_slip(Path::new(STATE), false, &error),
            )
        };
        assert_slip(
            &created(STATE, libc::EEXIST),
            "kestrike-bind: File exists (os error 17)",
            &["the state directory /run/kb exists and is no directory"],
            &[fresh],
        );
        assert_slip(
            &created(STATE, libc::ENOTDIR),
            "kestrike-bind: Not a directory (os error 20)",
            &[
                "an entry above the state directory /run/kb, or that entry named with a trailing \
                 separator, is no directory",
            ],
            &[fresh],
        );
        assert_slip(
            &created("/run/kb/a", libc::ENOTDIR),
            "kestrike-bind: Not a directory (os error 20)",
            &[
                "an entry above /run/kb/a, on the way to the state directory /run/kb, or that \
                 entry named with a trailing separator, is no directory",
            ],
            &[fresh],
        );
        let full = created(STATE, libc::ENOSPC);
        assert_eq!(
            full,
            ["kestrike-bind: No space left on device (os error 28)"]
        );
        let proc = refused_at("/proc/1", StateDirFault::Untrusted(PathFault::Proc));
        assert_eq!(state_dir_slip(Path::new(STATE), false, &proc), None);
        let unread = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(state_dir_slip(Path::new(STATE), false, &unread), None);
    }

    #[test]
    fn a_state_directory_entry_that_a_call_could_not_examine_names_the_entry_and_the_error() {
        let unexamined = |path: &str, step, errno, release| {
            let cause = io::Error::from_raw_os_error(errno);
            let error = refused_at(path, StateDirFault::Unexamined(step, cause));
            assert_eq!(error.kind(), io::Error::from_raw_os_error(errno).kind());
            let first = format!("kestrike-bind: {error}");
            printed(first, state_dir_slip(Path::new(STATE), release, &error))
        };
        let failed = io::Error::from_raw_os_error(libc::EIO).to_string();
        let absent = io::Error::from_raw_os_error(libc::ENOENT).to_string();
        let unread = "where this is the state directory of this volume, escalate with this output \
                      to the owner of the host's bindings, and name no other directory in its \
                      place: its record and its lock were not read; where another directory was \
                      meant, give that one";
        assert_eq!(
            unexamined("/run", PathFault::Unread, libc::EIO, false),
            [
                format!("kestrike-bind: /run: {failed}"),
                format!(
                    "kestrike-bind: cause: /run, on the way to the state directory /run/kb, could \
                     not be opened, or its file system type or metadata read: {failed}"
                ),
                format!("kestrike-bind: remedy: {unread}"),
            ]
        );
        assert_eq!(
            unexamined("/run", PathFault::Unread, libc::EIO, true)[2],
            format!("kestrike-bind: remedy: {HELD}")
        );
        assert_eq!(
            unexamined(STATE, PathFault::Unresolved, libc::EIO, false)[2],
            format!("kestrike-bind: remedy: {unread}"),
            "a bind whose path's resolution answered another error than a missing entry"
        );
        let resolved = "name the --state-dir by an absolute path whose links all resolve";
        assert_eq!(
            unexamined(STATE, PathFault::Unresolved, libc::ENOENT, false),
            [
                format!("kestrike-bind: /run/kb: {absent}"),
                format!(
                    "kestrike-bind: cause: the path of the state directory /run/kb does not \
                     resolve at /run/kb: the read of its canonical form, of the current \
                     directory or of a link's target answered {absent}"
                ),
                format!("kestrike-bind: remedy: {resolved}"),
            ]
        );
        assert_slip(
            &unexamined("/run/kb/a", PathFault::Unread, libc::ENOTDIR, false),
            "kestrike-bind: /run/kb/a: Not a directory (os error 20)",
            &[
                "an entry above /run/kb/a, on the way to the state directory /run/kb, or that \
                 entry named with a trailing separator, is no directory",
            ],
            &[FRESH],
        );
        let below_a_file = io::Error::from_raw_os_error(libc::ENOTDIR).to_string();
        for (release, remedy) in [(false, unread), (true, "whose links all resolve")] {
            assert_slip(
                &unexamined(STATE, PathFault::Unresolved, libc::ENOTDIR, release),
                "kestrike-bind: /run/kb: Not a directory (os error 20)",
                &[
                    "the path of the state directory /run/kb does not resolve at /run/kb",
                    &below_a_file,
                ],
                &[remedy],
            );
        }
    }

    #[test]
    fn a_refused_state_directory_of_a_release_names_the_binding_s_directory_and_no_new_one() {
        let held = "give --state-dir the directory that holds this binding's record";
        let rows = [
            (
                PathFault::Owner(1000),
                "/run can hold entries user 1000 placed",
            ),
            (
                PathFault::Overflow(65534),
                "run kestrike-bind as root of the host's own user namespace",
            ),
            (
                PathFault::Writable(0o1777),
                "/run can hold entries another user placed",
            ),
            (PathFault::FileSystem(0x6969), held),
        ];
        for (fault, kept) in rows {
            let error = refused_at("/run", StateDirFault::Untrusted(fault));
            let released = state_dir_slip(Path::new(STATE), true, &error);
            let released = released.expect("premise: a slip at a release");
            for word in [held, kept, "escalate with this output"] {
                assert!(
                    released.remedy.contains(word),
                    "{fault:?}: {word}: {released:?}"
                );
            }
            for word in ["new directory", "creates"] {
                assert!(
                    !released.remedy.contains(word),
                    "{fault:?}: {word}: {released:?}"
                );
            }
            let bound = state_dir_slip(Path::new(STATE), false, &error);
            let bound = bound.expect("premise: a slip at a bind");
            assert!(
                bound.remedy.contains(
                    "and of mode 0700 where it exists, which the tool creates with mode 0700 \
                     where it is absent; for a volume that an owner attaches, name one outside \
                     /run and /var/run"
                ),
                "{fault:?}: {bound:?}"
            );
            assert!(
                !bound.remedy.contains("under /run,"),
                "{fault:?}: {bound:?}"
            );
            assert_eq!(bound.cause, released.cause, "{fault:?}");
        }
        for errno in [libc::EEXIST, libc::ENOTDIR] {
            let made = StateDirFault::Create(io::Error::from_raw_os_error(errno));
            let released = state_dir_slip(Path::new(STATE), true, &refused_at(STATE, made));
            let released = released.expect("premise: a slip at a release");
            assert!(released.remedy.contains(held), "{errno}: {released:?}");
            assert!(
                !released.remedy.contains("creates"),
                "{errno}: {released:?}"
            );
        }
        let error = refused_at("/run", StateDirFault::Untrusted(PathFault::Unresolved));
        let released = state_dir_slip(Path::new(STATE), true, &error);
        let released = released.expect("premise: a slip at a release");
        for word in [
            "name the directory that holds this binding's record by an absolute path whose links all resolve",
            "where no such path reaches it, escalate with this output",
            "change no entry on the way to it",
        ] {
            assert!(released.remedy.contains(word), "{word}: {released:?}");
        }
        let bound = state_dir_slip(Path::new(STATE), false, &error);
        let bound = bound.expect("premise: a slip at a bind");
        assert_eq!(
            bound.remedy,
            "name the --state-dir by an absolute path whose links all resolve"
        );
        assert_eq!(bound.cause, released.cause);
    }

    #[test]
    fn a_refused_state_directory_takes_its_remedy_from_the_request_s_action() {
        let failed = io::Error::from_raw_os_error(libc::EIO);
        let cause = format!(
            "the state directory /run/kb could not be opened, or its file system type or \
             metadata read: {failed}"
        );
        let error = refused_at(STATE, StateDirFault::Unexamined(PathFault::Unread, failed));
        let rows = [
            (
                release_request(&[]),
                "give --state-dir the directory that holds this binding's record",
            ),
            (
                bind_request(&[]),
                "where this is the state directory of this volume, escalate with this output to \
                 the owner of the host's bindings, and name no other directory in its place",
            ),
            (
                bind_request(&["--earlier-boot"]),
                "give --state-dir the directory that holds this binding's record",
            ),
        ];
        for (arguments, remedy) in rows {
            let slip = state_dir_refused(&arguments, &error);
            let slip = slip.expect("premise: a slip for a directory that could not be opened");
            assert_eq!(slip.cause, cause);
            assert!(slip.remedy.starts_with(remedy), "{slip:?}");
            assert!(
                !slip.remedy.contains("creates"),
                "a directory whose record was not read is no directory to make anew: {slip:?}"
            );
        }
    }

    #[test]
    fn a_bind_the_state_directory_rule_refuses_escalates_where_the_directory_held_the_volume_s_binding()
     {
        let before = "where a bind of this volume was ever started with this state directory, whatever \
                      it printed, change nothing and escalate with this output to the owner of the \
                      host's bindings";
        let another = "name a --state-dir that root alone owns and can write";
        let faults = [
            PathFault::Owner(1000),
            PathFault::Overflow(65534),
            PathFault::Writable(0o1777),
            PathFault::FileSystem(0x6969),
        ];
        for (fault, path) in faults
            .into_iter()
            .flat_map(|fault| [(fault, "/run"), (fault, STATE)])
        {
            let error = refused_at(path, StateDirFault::Untrusted(fault));
            let bound = state_dir_slip(Path::new(STATE), false, &error);
            let bound = bound.expect("premise: a slip at a bind");
            let places = (bound.remedy.find(before), bound.remedy.find(another));
            assert!(
                matches!(places, (Some(escalation), Some(named)) if escalation < named),
                "{fault:?} at {path}: the escalation stands ahead of another directory: {bound:?}"
            );
            let released = state_dir_slip(Path::new(STATE), true, &error);
            let released = released.expect("premise: a slip at a release");
            assert!(!released.remedy.contains(before), "{fault:?}: {released:?}");
        }
        for errno in [libc::EEXIST, libc::ENOTDIR] {
            let made = StateDirFault::Create(io::Error::from_raw_os_error(errno));
            let bound = state_dir_slip(Path::new(STATE), false, &refused_at(STATE, made));
            let bound = bound.expect("premise: a slip at a bind");
            assert!(
                bound.remedy.starts_with(another),
                "{errno}: no directory stands at the path, so none held a binding: {bound:?}"
            );
        }
    }

    fn manifest_lines(error: &WcError) -> Vec<String> {
        let path = Path::new(MANIFEST);
        let first = format!("kestrike-bind: write-combining manifest {MANIFEST}: {error}");
        printed(first, manifest_slip(path, error))
    }

    #[test]
    fn an_entry_at_the_manifest_s_path_that_is_no_regular_file_carries_its_cause_and_remedy() {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("kestrike-bind-manifest-{}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .expect("premise: a fresh directory of this case");
        let (directory, fifo, socket) =
            (dir.join("directory"), dir.join("fifo"), dir.join("socket"));
        std::fs::create_dir(&directory).unwrap();
        let named =
            |path: &Path| std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        let (fifo_name, socket_name) = (named(&fifo), named(&socket));
        // SAFETY: each name is a NUL-terminated path that outlives its call.
        let made = unsafe {
            (
                libc::mkfifo(fifo_name.as_ptr(), 0o600),
                libc::mknod(socket_name.as_ptr(), libc::S_IFSOCK | 0o600, 0),
            )
        };
        assert_eq!(made, (0, 0), "premise: a FIFO and a socket of this case");
        let mut seen = Vec::new();
        for path in [&directory, &fifo, &socket, Path::new("/dev/null")] {
            let error = WcManifest::read(path).expect_err("premise: no manifest is read");
            let first = format!("write-combining manifest {}: {error}", path.display());
            seen.push((path.to_owned(), first, manifest_slip(path, &error)));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        for (path, first, slip) in seen {
            let file = path.display();
            assert_eq!(
                first,
                format!("write-combining manifest {file}: Manifest(\"file\")")
            );
            let slip = slip.unwrap_or_else(|| panic!("{file} carries no cause and no remedy"));
            assert!(
                slip.cause.starts_with(&format!(
                    "{file} is no regular file, as a directory, a FIFO"
                )),
                "{slip:?}"
            );
            assert_eq!(
                slip.remedy,
                "give --wc-manifest the path of the manifest's own regular file"
            );
        }
    }

    #[test]
    fn a_refused_manifest_names_the_file_and_the_condition_its_code_stands_for() {
        let file = |step, kind| WcError::ManifestFile {
            step,
            kind,
            os_error: None,
        };
        let failed = io::Error::from_raw_os_error(libc::EIO);
        let unanswered = WcError::ManifestFile {
            step: ManifestStep::Fstat,
            kind: failed.kind(),
            os_error: failed.raw_os_error(),
        };
        let link = io::Error::from_raw_os_error(libc::ELOOP).kind();
        let named = "give --wc-manifest the path";
        let cases: [(WcError, &str, &[&str], &[&str]); 14] = [
            (
                file(ManifestStep::Read, io::ErrorKind::FileTooLarge),
                "file",
                &["/etc/kestrike/wc.manifest holds more than 1048576 bytes"],
                &["kestrike-bind --help"],
            ),
            (
                file(ManifestStep::Open, io::ErrorKind::InvalidData),
                "file",
                &[
                    "/etc/kestrike/wc.manifest is no regular file, as a directory, a FIFO, a socket or a device is",
                    "or the reopen of its pin through /proc/thread-self/fd reached another file",
                ],
                &[named],
            ),
            (
                unanswered,
                "file",
                &[
                    "the fstat of /etc/kestrike/wc.manifest answered Input/output error (os error 5)",
                ],
                &[named, "where it names that file, escalate with this output"],
            ),
            (
                file(ManifestStep::Read, io::ErrorKind::Interrupted),
                "file",
                &["the read of /etc/kestrike/wc.manifest answered operation interrupted"],
                &[named],
            ),
            (
                file(ManifestStep::Fstatfs, io::ErrorKind::Interrupted),
                "file",
                &["the fstatfs of /etc/kestrike/wc.manifest answered operation interrupted"],
                &[named, "where it names that file, escalate with this output"],
            ),
            (
                file(ManifestStep::Open, io::ErrorKind::NotFound),
                "file",
                &["no file stands at /etc/kestrike/wc.manifest"],
                &[named],
            ),
            (
                file(ManifestStep::Identity, io::ErrorKind::NotFound),
                "file",
                &[
                    "the tool opened /etc/kestrike/wc.manifest and could not read the device, the \
                     inode or the mount ID of the opened file or of its pin",
                    "the failed read's error is of the kind NotFound",
                ],
                &["run the bind again"],
            ),
            (
                file(ManifestStep::Identity, io::ErrorKind::PermissionDenied),
                "file",
                &[
                    "the tool opened /etc/kestrike/wc.manifest and could not read",
                    "the failed read's error is of the kind PermissionDenied",
                ],
                &["run the bind again"],
            ),
            (
                file(ManifestStep::Open, link),
                "file",
                &[
                    "/etc/kestrike/wc.manifest is a symbolic link",
                    "or its path passes more links",
                ],
                &[named],
            ),
            (
                WcManifest::read(Path::new("/")).expect_err("premise: / is a directory"),
                "file",
                &[
                    "/etc/kestrike/wc.manifest is no regular file, as a directory, a FIFO",
                    "or the reopen of its pin through /proc/thread-self/fd reached another file",
                ],
                &[named],
            ),
            (
                file(ManifestStep::Open, io::ErrorKind::PermissionDenied),
                "file",
                &["the open of /etc/kestrike/wc.manifest was denied"],
                &[named],
            ),
            (
                file(ManifestStep::Fstatfs, io::ErrorKind::PermissionDenied),
                "file",
                &["the fstatfs of /etc/kestrike/wc.manifest was denied"],
                &[named],
            ),
            (
                file(ManifestStep::Read, io::ErrorKind::InvalidData),
                "file",
                &["/etc/kestrike/wc.manifest holds bytes outside UTF-8"],
                &["kestrike-bind --help"],
            ),
            (
                file(ManifestStep::Open, io::ErrorKind::NotADirectory),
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
        let unread = manifest_lines(&file(ManifestStep::Identity, link)).join("\n");
        for other in [
            "no regular file",
            "another file",
            "symbolic link",
            "give --wc-manifest",
        ] {
            assert!(
                !unread.contains(other),
                "a failed identity read names {other:?}: {unread}"
            );
        }
        let parsed = |text: &str| WcManifest::parse(text).expect_err("premise: a refused manifest");
        let fields = "kernel=k\nconfig_sha256=c\npatch=p\n";
        let module = |line: &str| parsed(&format!("{fields}{line}"));
        let cases: [(WcError, &str, &[&str], &[&str]); 10] = [
            (
                WcError::Manifest("mode"),
                "mode",
                &[
                    "group or other users write",
                    "another user could have changed it",
                ],
                &[
                    "approving deployment install the manifest again",
                    "--wc-manifest /etc/kestrike/wc.manifest",
                ],
            ),
            (
                WcError::Manifest("owner"),
                "owner",
                &["owned by another user than root"],
                &["approving deployment install the manifest again"],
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
            let lines = manifest_lines(&error);
            assert_slip(&lines, &first, cause, remedy);
            assert!(
                lines[2].contains(MANIFEST),
                "the remedy names the manifest to correct: {lines:#?}"
            );
        }
        assert_eq!(
            manifest_lines(&WcError::Manifest("file system")),
            [format!(
                "kestrike-bind: write-combining manifest {MANIFEST}: Manifest(\"file system\")"
            )]
        );
    }

    #[test]
    fn a_module_file_names_its_absence_or_which_of_owner_and_mode_fails() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        let owner = unsafe { libc::geteuid() };
        let first = |path: &Path| {
            format!(
                "kestrike-bind: {} must be root-owned and writable by root only",
                path.display()
            )
        };
        let lines = |path: &Path, read: &io::Result<std::fs::Metadata>| {
            printed(first(path), module_file_slip(path, read, 0))
        };
        let installed = "install the approved module file at";
        let absent = Path::new("/m/absent.ko");
        assert_slip(
            &lines(absent, &Err(io::ErrorKind::NotFound.into())),
            &first(absent),
            &["absent.ko is absent"],
            &[installed, "approving deployment"],
        );
        let below = Path::new("/dev/null/inner.ko");
        let read = std::fs::metadata(below);
        assert!(
            read.as_ref()
                .is_err_and(|error| error.kind() != io::ErrorKind::NotFound),
            "premise: an entry below a file is unreadable and not absent: {read:?}"
        );
        assert_slip(
            &lines(below, &read),
            &first(below),
            &["could not be read"],
            &[installed],
        );
        let file = Path::new("/m/vfio-pci.ko");
        // SAFETY: `c"vfio-pci.ko"` supplies a valid NUL-terminated name to `memfd_create`.
        let held = unsafe { libc::memfd_create(c"vfio-pci.ko".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(held >= 0, "premise: {}", io::Error::last_os_error());
        // SAFETY: `memfd_create` succeeded, so `held` is an open descriptor that this case alone owns.
        let held = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(held) };
        held.set_permissions(std::fs::Permissions::from_mode(0o644))
            .unwrap();
        let owned = lines(file, &held.metadata());
        match owner {
            0 => assert_eq!(owned, [first(file)], "a root-owned file at 0644 passes"),
            _ => {
                assert_slip(
                    &owned,
                    &first(file),
                    &[&format!("user {owner} owns it")],
                    &[installed],
                );
                assert!(!owned[1].contains("write it"), "{owned:#?}");
            }
        }
        held.set_permissions(std::fs::Permissions::from_mode(0o666))
            .unwrap();
        let writable = lines(file, &held.metadata());
        assert_slip(
            &writable,
            &first(file),
            &["can write it (mode 0666)"],
            &[installed],
        );
        assert_eq!(writable[1].contains("owns it"), owner != 0, "{writable:#?}");
    }

    #[test]
    fn a_module_file_is_refused_unless_its_owner_alone_can_write_it() {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        let owner = unsafe { libc::geteuid() };
        // SAFETY: `c"module.ko"` supplies a valid NUL-terminated name to `memfd_create`.
        let held = unsafe { libc::memfd_create(c"module.ko".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(held >= 0, "premise: {}", io::Error::last_os_error());
        // SAFETY: `memfd_create` succeeded, so `held` is an open descriptor that this case alone owns.
        let held = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(held) };
        let file = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
        let first = format!(
            "kestrike-bind: {} must be root-owned and writable by root only",
            file.display()
        );
        let refusal =
            |owner| module_refusal(&file, owner).map(|(first, slip)| printed(first, Some(slip)));
        for (mode, written) in [
            (0o644, None),
            (0o600, None),
            (0o664, Some("0664")),
            (0o646, Some("0646")),
            (0o666, Some("0666")),
        ] {
            held.set_permissions(std::fs::Permissions::from_mode(mode))
                .unwrap();
            let lines = refusal(owner);
            match written {
                None => assert_eq!(lines, None, "mode {mode:o}"),
                Some(printed) => {
                    let lines = lines.unwrap_or_else(|| panic!("mode {mode:o} passed"));
                    let cause = format!("its group or other users can write it (mode {printed})");
                    assert_slip(&lines, &first, &[&cause], &[]);
                    assert!(!lines[1].contains("owns it"), "{lines:#?}");
                }
            }
        }
        held.set_permissions(std::fs::Permissions::from_mode(0o644))
            .unwrap();
        let other = refusal(owner.wrapping_add(1)).expect("a file of another owner is refused");
        assert_slip(&other, &first, &[&format!("user {owner} owns it")], &[]);
        assert!(!other[1].contains("write it"), "{other:#?}");
        let absent = Path::new("/proc/self/fd/4294967295");
        let (line, slip) = module_refusal(absent, owner).expect("an absent file is refused");
        assert_eq!(
            line,
            "kestrike-bind: /proc/self/fd/4294967295 must be root-owned and writable by root only"
        );
        let cause = slip.cause;
        assert_eq!(cause, "the module file /proc/self/fd/4294967295 is absent");
    }

    fn bind_lines(
        error: &BindError,
        arguments: &Arguments,
        manifest: Option<&WcManifest>,
    ) -> Vec<String> {
        eni_lines(error, arguments, manifest, &EniClasses::default())
    }

    fn eni_lines(
        error: &BindError,
        arguments: &Arguments,
        manifest: Option<&WcManifest>,
        classes: &EniClasses,
    ) -> Vec<String> {
        let refusal = Refusal {
            error,
            slip: bind_slip(error, arguments, manifest, classes),
        };
        let printed = format!("kestrike-bind: {refusal}");
        printed.lines().map(str::to_owned).collect()
    }

    fn approving(modules: &str) -> WcManifest {
        WcManifest::parse(&format!("kernel=k\nconfig_sha256=c\npatch=p\n{modules}"))
            .expect("premise: a well-formed manifest")
    }

    #[test]
    fn a_kernel_refusal_names_the_comparison_that_failed_with_both_texts() {
        let refused = |mismatch| BindError::Wc(WcError::Kernel(mismatch));
        let (bind, release) = (bind_request(&[]), release_request(&[]));
        let release_text = KernelFault::Release {
            running: "6.12.0-other".into(),
            approved: "6.1.0-wc".into(),
        };
        let digest = KernelFault::Digest {
            release: "6.1.0-wc".into(),
            computed: "ab12".into(),
            approved: "cd34".into(),
        };
        let blank = |approved: &str| KernelFault::Release {
            running: "6.1.0-wc".into(),
            approved: approved.into(),
        };
        let blank_digest = KernelFault::Digest {
            release: "6.1.0-wc".into(),
            computed: "ab12".into(),
            approved: "ab12\t".into(),
        };
        let cases: [(KernelFault, &Arguments, &[&str], &[&str]); 10] = [
            (
                blank("6.1.0-wc "),
                &bind,
                &[
                    "release 6.1.0-wc differs from kernel=\"6.1.0-wc \" (its white space is part of the value) of the manifest /etc/kestrike/wc.manifest",
                ],
                &[
                    "have the approving deployment write the kernel= line of the manifest /etc/kestrike/wc.manifest with the value 6.1.0-wc and no white space around it",
                ],
            ),
            (
                blank("6.1.0-wc "),
                &release,
                &[
                    "differs from kernel=\"6.1.0-wc \" (its white space is part of the value) of the manifest the record /run/kb/mappings holds",
                ],
                &[
                    "escalate with this output",
                    "leave the record /run/kb/mappings in place",
                ],
            ),
            (
                blank(" 6.2.0"),
                &bind,
                &[
                    "differs from kernel=\" 6.2.0\" (its white space is part of the value) of the manifest",
                ],
                &[
                    "the manifest the approving deployment wrote for 6.1.0-wc",
                    "boot the kernel \" 6.2.0\" (its white space is part of the value)",
                ],
            ),
            (
                blank_digest,
                &bind,
                &[
                    "SHA-256 of /boot/config-6.1.0-wc is ab12",
                    "is \"ab12\\t\" (its white space is part of the value)",
                ],
                &[
                    "have the approving deployment write the config_sha256= line of the manifest /etc/kestrike/wc.manifest with the value ab12 and no white space around it",
                ],
            ),
            (
                KernelFault::ReleaseUnread {
                    approved: "6.1.0-wc".into(),
                },
                &bind,
                &[
                    "/proc/sys/kernel/osrelease",
                    "kernel=6.1.0-wc of the manifest /etc/kestrike/wc.manifest",
                    "could not be read, a mount covers it, or the mount table cannot be read or fails its check, so it is not compared with kernel=6.1.0-wc",
                ],
                &[
                    "host's own mount namespace",
                    "where /proc/sys/kernel/osrelease reads the running release",
                ],
            ),
            (
                release_text.clone(),
                &bind,
                &[
                    "release 6.12.0-other differs from kernel=6.1.0-wc of the manifest /etc/kestrike/wc.manifest",
                ],
                &[
                    "or, once every binding of this host is released, boot the kernel 6.1.0-wc",
                    "the manifest the approving deployment wrote for 6.12.0-other",
                ],
            ),
            (
                release_text,
                &release,
                &["differs from kernel=6.1.0-wc of the manifest the record /run/kb/mappings holds"],
                &[
                    "escalate with this output",
                    "leave the record /run/kb/mappings in place",
                ],
            ),
            (
                KernelFault::ConfigUnread {
                    release: "6.1.0-wc".into(),
                    approved: "cd34".into(),
                },
                &bind,
                &[
                    "/boot/config-6.1.0-wc could not be read",
                    "config_sha256=cd34",
                ],
                &["restore /boot/config-6.1.0-wc from the running kernel's package"],
            ),
            (
                digest.clone(),
                &bind,
                &["SHA-256 of /boot/config-6.1.0-wc is ab12", "is cd34"],
                &[
                    "the manifest the approving deployment wrote for this configuration",
                    "or, once every binding of this host is released, boot the kernel 6.1.0-wc with a /boot/config-6.1.0-wc whose SHA-256 is cd34",
                ],
            ),
            (
                digest,
                &release,
                &["is ab12", "the record /run/kb/mappings holds is cd34"],
                &[
                    "first have each other binding of this host whose release passes under the present /boot/config-6.1.0-wc released by its owner, once its dataplane has stopped; then restore that file to the configuration the binding was made under",
                    "run this release again with the same arguments, with every other bind, release and client start kept off the directory until it takes its lock",
                    "where such a binding cannot be released or the file cannot be restored, escalate with this output",
                    "leave the record /run/kb/mappings in place",
                ],
            ),
        ];
        for (mismatch, arguments, cause, remedy) in cases {
            let lines = bind_lines(&refused(mismatch), arguments, None);
            assert_slip(&lines, "kestrike-bind: Wc(Kernel)", cause, remedy);
            let white_space_alone = remedy.iter().any(|act| act.contains("no white space"));
            if matches!(arguments.action, Action::Release) || white_space_alone {
                assert!(!lines[2].contains("boot the kernel"), "{lines:#?}");
            }
        }
    }

    #[test]
    fn an_interface_refusal_names_the_rule_its_symbol_stands_for_and_the_configuration_file() {
        let refused = |symbol| BindError::Wc(WcError::Interface(symbol));
        let first = |symbol: &str| format!("kestrike-bind: Wc(Interface(\"{symbol}\"))");
        let (bind, release) = (bind_request(&[]), release_request(&[]));
        let manifest = approving("");
        let boot = "once every binding of this host is released, boot a kernel whose configuration \
                    meets the rule kestrike-bind --help states";
        let escalate = "escalate with this output to the owner of the host's bindings";
        let rows: [(&str, &str, &str); 5] = [
            (
                "CONFIG_IOMMUFD",
                "/boot/config-k assigns CONFIG_IOMMUFD",
                boot,
            ),
            (
                "CONFIG_VFIO_DEVICE_CDEV",
                "/boot/config-k assigns CONFIG_VFIO_DEVICE_CDEV",
                boot,
            ),
            (
                "CONFIG_VFIO_IOMMU_TYPE1",
                "the host has a guest IOMMU, and /boot/config-k holds CONFIG_VFIO_IOMMU_TYPE1 at \
                 neither y nor m",
                boot,
            ),
            (
                "CONFIG_VFIO_NOIOMMU",
                "the host has no guest IOMMU, and /boot/config-k does not hold \
                 CONFIG_VFIO_NOIOMMU at y",
                boot,
            ),
            (
                "iommu",
                "the IOMMU class /sys/class/iommu could not be read, or a mount covers it",
                "run kestrike-bind in the host's own mount namespace",
            ),
        ];
        for (symbol, cause, remedy) in rows {
            let bound = bind_lines(&refused(symbol), &bind, Some(&manifest));
            assert_slip(&bound, &first(symbol), &[cause], &[remedy, escalate]);
            let released = bind_lines(&refused(symbol), &release, None);
            assert_slip(
                &released,
                &first(symbol),
                &[&cause.replace(
                    "/boot/config-k",
                    "/boot/config-<release> of the running kernel",
                )],
                &[escalate, "leave the record /run/kb/mappings in place"],
            );
            for word in ["boot a kernel", "run kestrike-bind", "run the release"] {
                assert!(!released[2].contains(word), "{word}: {released:#?}");
            }
        }
        let unknown = bind_lines(&refused("CONFIG_OTHER"), &bind, Some(&manifest));
        assert_eq!(unknown, [first("CONFIG_OTHER")]);
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/bind/wc.rs");
        let source = std::fs::read_to_string(source).expect("premise: the kernel check's source");
        let checked = source
            .split_once("\nimpl Host {")
            .map_or("", |(_, checked)| checked);
        let mut refuses: Vec<&str> = (source.lines())
            .filter(|line| line.starts_with("const ") && line.contains("\"CONFIG_"))
            .flat_map(|line| line.split('"').skip(1).step_by(2))
            .chain(
                (checked.match_indices("WcError::Interface(\""))
                    .filter_map(|(at, mark)| checked[at + mark.len()..].split('"').next()),
            )
            .collect();
        refuses.sort_unstable();
        let mut held: Vec<&str> = rows.iter().map(|(symbol, ..)| *symbol).collect();
        held.sort_unstable();
        assert_eq!(
            refuses, held,
            "(the symbols the kernel check's source refuses with, the symbols this case holds)"
        );
    }

    #[test]
    fn a_control_character_of_a_cause_or_remedy_prints_as_its_escape() {
        let slip = Slip {
            cause: "/run/a\nkestrike-bind: remedy: forged\u{1b}[2K".to_owned(),
            remedy: "give --state-dir /run/b\r".to_owned(),
        };
        assert_eq!(
            slip.lines(),
            [
                r"kestrike-bind: cause: /run/a\nkestrike-bind: remedy: forged\u{1b}[2K",
                r"kestrike-bind: remedy: give --state-dir /run/b\r",
            ]
        );
    }

    #[test]
    fn a_state_directory_outside_utf_8_prints_no_release_command() {
        use std::os::unix::ffi::OsStrExt;
        let mut arguments = release_request(&[]);
        arguments.state_dir = PathBuf::from(std::ffi::OsStr::from_bytes(b"/run/a\xffb"));
        let lines = bind_lines(&already_bound(&arguments), &arguments, None);
        assert!(
            lines[2].contains(
                "release it with kestrike-bind --release and the same --state-dir and \
                 --other-state-dir arguments this command gave"
            ),
            "{lines:#?}"
        );
        assert!(!lines[2].contains("--release --state-dir"), "{lines:#?}");
    }

    #[test]
    fn an_empty_other_state_dir_counts_as_given() {
        let absent = BindError::Mappings(MappingsError::Io(io::ErrorKind::NotFound.into()));
        let lines = bind_lines(&absent, &release_request(&["--other-state-dir", ""]), None);
        assert_slip(
            &lines,
            "kestrike-bind: Mappings(Io(Kind(NotFound))): entity not found",
            &["or an --other-state-dir names no directory"],
            &["each --other-state-dir"],
        );
    }

    #[test]
    fn a_loaded_refusal_at_a_bind_names_the_one_condition_of_the_manifest_it_read() {
        let refused = |name: &str| BindError::Wc(WcError::Loaded(name.into()));
        let first = |name: &str| format!("kestrike-bind: Wc(Loaded(\"{name}\"))");
        let (bind, release) = (bind_request(&[]), release_request(&[]));
        let unlined = approving("");
        let lined = approving(
            "module=vfio_pci:/lib/vfio-pci.ko:abc:DEF\nmodule=vfio:/lib/vfio.ko:abc:GHI\n",
        );
        let set = [
            "is loaded, or its state cannot be read, with no module=",
            "is not loaded",
            "srcversion",
        ];
        assert_slip(
            &bind_lines(&refused("vfio_pci"), &bind, Some(&unlined)),
            &first("vfio_pci"),
            &["the manifest /etc/kestrike/wc.manifest holds no module=vfio_pci: line"],
            &[
                "the manifest the approving deployment wrote",
                "the approved vfio_pci module's line",
            ],
        );
        for (name, srcversion, file) in [
            ("vfio_pci", "DEF", "/lib/vfio-pci.ko"),
            ("vfio", "GHI", "/lib/vfio.ko"),
        ] {
            let listed = bind_lines(&refused(name), &bind, Some(&lined));
            assert_slip(
                &listed,
                &first(name),
                &[
                    &format!(
                        "the manifest /etc/kestrike/wc.manifest approves {name} at srcversion \
                         {srcversion}"
                    ),
                    &format!("/sys/module/{name}/srcversion reads none"),
                    "is read beside a mount table that cannot be read or fails its check) or another",
                ],
                &[
                    &format!(
                        "where a mount covers /sys/module/{name} or the mount table cannot be read or fails its check, run kestrike-bind in \
                         the host's own mount namespace; otherwise load the approved {name} module from the approving deployment's file, \
                         whose SHA-256 and srcversion match the line for {file}"
                    ),
                    &format!(
                        "where another {name} is loaded, replace it with that file once every binding of this host is released"
                    ),
                ],
            );
            assert!(!listed[1].contains("with no module="), "{listed:#?}");
        }
        for name in ["vfio", "vfio_pci_core"] {
            let unlisted = bind_lines(&refused(name), &bind, Some(&unlined));
            assert_slip(
                &unlisted,
                &first(name),
                &[&format!(
                    "the module {name} is loaded, or its initstate could not be observed, and \
                     the manifest /etc/kestrike/wc.manifest holds no module={name}: line"
                )],
                &[
                    "the manifest the approving deployment wrote",
                    &format!(
                        "module={name}: line, or, once every binding of this host is released, unload {name}; where {name} is not \
                         loaded and a mount covers /sys/module/{name} or the mount table cannot be read or fails its check, run \
                         kestrike-bind in the host's own mount namespace"
                    ),
                ],
            );
            assert!(!unlisted[1].contains("is not loaded"), "{unlisted:#?}");
        }
        for (name, arguments, manifest) in [
            ("vfio_iommu_type1", &bind, Some(&unlined)),
            ("vfio", &bind, None),
            ("vfio", &release, None),
        ] {
            let lines = bind_lines(&refused(name), arguments, manifest);
            assert_eq!(lines[0], first(name), "{lines:#?}");
            assert_slip(&lines, &first(name), &set, &[]);
        }
        for manifest in [None, Some(&lined)] {
            let lines = bind_lines(&refused("vfio_pci"), &release, manifest);
            assert_slip(
                &lines,
                &first("vfio_pci"),
                &[
                    "the wc.modules line of the record /run/kb/mappings names no vfio_pci; or",
                    "is not loaded",
                    "srcversion",
                ],
                &[],
            );
            assert!(!lines[1].contains("its state cannot be read"), "{lines:#?}");
        }
        let recorded = bind_lines(&refused("vfio_pci"), &release, None);
        assert_slip(
            &recorded,
            &first("vfio_pci"),
            &[
                "the manifest the record /run/kb/mappings holds",
                "is not loaded",
            ],
            &[
                "where a mount covers /sys/module or the mount table cannot be read or fails its check, run the release in the host's own mount namespace",
                "where the record's wc.modules line names no vfio_pci, change no module and escalate with this output to the owner of the host's bindings",
                "otherwise first have every other binding of this host released by its owner, once its dataplane has stopped, and keep every bind and client start off this host until the modules that manifest approves stand, then load those modules from the approving deployment's files",
                "each in place of a loaded one of another srcversion",
                "run this release again with the same arguments, with every other bind, release and client start kept off the directory until it takes its lock",
                "where another binding cannot be released, as where its dataplane runs or its own release refuses, where that hold cannot be kept, or where the modules cannot be returned to the ones that manifest approves, escalate",
                "leave the record /run/kb/mappings in place",
            ],
        );
        let at = |words: &str| {
            let found = recorded[2].find(words);
            found.unwrap_or_else(|| panic!("{words}: {recorded:#?}"))
        };
        assert!(
            at("names no vfio_pci, change no module") < at("unload every other"),
            "the record's entry is read ahead of an unload: {recorded:#?}"
        );
        assert!(
            at("first have every other binding") < at("then load those modules"),
            "the other bindings stand ahead of a module change: {recorded:#?}"
        );
    }

    /// A remedy that sends a release to the same arguments says where a relative directory among them
    /// is read from: the next command reads such a directory from its own working directory, so the
    /// same words name another directory where that command starts elsewhere. Each row names one
    /// directory by a relative path, and the control, with absolute directories, keeps the words
    /// with no working directory in them.
    #[test]
    fn a_release_sent_to_the_same_arguments_is_sent_to_the_working_directory_of_a_relative_directory()
     {
        let digest = BindError::Wc(WcError::Kernel(KernelFault::Digest {
            release: "6.1.0-wc".into(),
            computed: "ab12".into(),
            approved: "cd34".into(),
        }));
        let loaded = BindError::Wc(WcError::Loaded("vfio_pci".into()));
        let same = "run this release again with the same arguments, ";
        let kept = "with every other bind, release and client start kept off the directory until it \
                    takes its lock";
        let from = "from the working directory this command ran in, ";
        let other = release_request(&["--other-state-dir", "b/state"]);
        let own = request(&["--release", "--state-dir", "kb"]);
        let absolute = release_request(&["--other-state-dir", "/run/b"]);
        let rows = [
            ("Digest, --other-state-dir b/state", &digest, &other, true),
            ("Loaded, --other-state-dir b/state", &loaded, &other, true),
            ("Digest, --state-dir kb", &digest, &own, true),
            ("Loaded, --state-dir kb", &loaded, &own, true),
            ("Digest, absolute directories", &digest, &absolute, false),
            ("Loaded, absolute directories", &loaded, &absolute, false),
        ];
        let mut unsaid = Vec::new();
        for (name, refused, arguments, relative) in rows {
            let lines = bind_lines(refused, arguments, None);
            let remedy = lines.get(2).map_or("", String::as_str);
            let expected = match relative {
                true => format!("{same}{from}{kept}"),
                false => format!("{same}{kept}"),
            };
            if !remedy.contains(&expected) {
                unsaid.push(name);
            }
        }
        assert!(
            unsaid.is_empty(),
            "each of these remedies names the same arguments and not the working directory that a \
             relative directory among them is read from, or names one with absolute directories: \
             {unsaid:?}"
        );
    }

    /// A mount table fails the write-combining check in two ways: it cannot be read, or it reads
    /// whole and fails the binder's check, as where two of its records carry one mount ID. Each row
    /// gives a scratch host a table that fails the second way and hands the refusal that
    /// `check_wc_loaded` gives there to the tool's lines. The control table differs from that one in
    /// a single mount ID and passes, so each record of both parses. The lines name both ways. The
    /// remedy of a listed module and of a release gives the run in the host's own mount namespace
    /// as its first act, ahead of a module's load: a remedy that names an unreadable table alone
    /// sends an operator who can read the table to its next branch, the load. The remedy of an
    /// unlisted module names the manifest and the unload first and the namespace behind them,
    /// under "where vfio is not loaded".
    #[test]
    fn a_loaded_refusal_over_a_table_that_reads_and_fails_names_both_ways_and_the_namespace_first()
    {
        use std::os::fd::AsRawFd as _;
        struct Row<'a> {
            name: &'a str,
            /// How many lines of `lined` the row's manifest holds, from the first.
            approved: usize,
            arguments: &'a Arguments,
            /// Whether the tool's lines read that manifest, as a bind's do and a release's do not.
            given: bool,
            /// The module the refusal names.
            refused: &'a str,
            cause: Option<&'a str>,
            /// Whether the remedy starts with `remedy` or holds it at a later place.
            starts: bool,
            remedy: &'a str,
        }
        let lined = [
            ("vfio_pci", "/lib/vfio-pci.ko", "DEF"),
            ("vfio", "/lib/vfio.ko", "GHI"),
            ("vfio_pci_core", "/lib/vfio-pci-core.ko", "JKL"),
        ];
        let (bind, release) = (bind_request(&[]), release_request(&[]));
        let rows = [
            Row {
                name: "listed",
                approved: 3,
                arguments: &bind,
                given: true,
                refused: "vfio_pci",
                cause: Some(
                    "or is read beside a mount table that cannot be read or fails its check",
                ),
                starts: true,
                remedy: "where a mount covers /sys/module/vfio_pci or the mount table cannot be read or fails its check, run kestrike-bind in the host's own mount namespace; otherwise load",
            },
            Row {
                name: "unlisted",
                approved: 1,
                arguments: &bind,
                given: true,
                refused: "vfio",
                cause: None,
                starts: false,
                remedy: "where vfio is not loaded and a mount covers /sys/module/vfio or the mount table cannot be read or fails its check, run kestrike-bind in the host's own mount namespace",
            },
            Row {
                name: "release",
                approved: 3,
                arguments: &release,
                given: false,
                refused: "vfio_pci",
                cause: Some(
                    "or none (the module is loaded with none, stands under a mount, or is read beside a mount table that cannot be read or fails its check)",
                ),
                starts: true,
                remedy: "where a mount covers /sys/module or the mount table cannot be read or fails its check, run the release in the host's own mount namespace; ",
            },
        ];
        for row in rows {
            let (name, refused) = (row.name, row.refused);
            let approved = &lined[..row.approved];
            let modules: String = (approved.iter())
                .map(|(module, file, srcversion)| {
                    format!("module={module}:{file}:abc:{srcversion}\n")
                })
                .collect();
            let manifest = approving(&modules);
            let root = state_scratch(&format!("table-fails-{name}"));
            let file = |relative: &str, text: &str| {
                let path = root.join(relative);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            };
            // The modules the manifest approves are loaded and report their approved `srcversion`;
            // no other module of the three stands under `sys/module`.
            for (module, _, srcversion) in approved {
                file(&format!("sys/module/{module}/initstate"), "live\n");
                let reported = format!("{srcversion}\n");
                file(&format!("sys/module/{module}/srcversion"), &reported);
            }
            // The cover rule shows an entry below `sys` only where the base stands on the mount the
            // table selects there, so the `sysfs` record carries the ID of the mount that holds the
            // scratch `sys` directory. The root's record, the parent the table omits and the
            // control's `tmpfs` record take the next three numbers.
            let held = std::fs::File::open(root.join("sys")).unwrap();
            let info = format!("/proc/self/fdinfo/{}", held.as_raw_fd());
            let info = std::fs::read_to_string(info).unwrap();
            let on: u64 = (info.lines())
                .find_map(|line| line.strip_prefix("mnt_id:\t"))
                .expect("premise: procfs reports the descriptor's mount ID")
                .parse()
                .unwrap();
            let (on_root, omitted, own) = (on + 1, on + 2, on + 3);
            // A `tmpfs` at `/mnt` covers no path the check reads. Under its own ID the table passes
            // the binder's check; under the root record's ID the same records fail it.
            let table = |mnt: u64| {
                format!(
                    "{on_root} {omitted} 0:20 / / rw - xfs /dev/nvme0n1p1 rw\n\
                     {on} {omitted} 0:21 / /sys rw - sysfs sysfs rw\n\
                     {mnt} {omitted} 0:22 / /mnt rw - tmpfs tmpfs rw\n"
                )
            };
            let host = Host {
                sys: root.join("sys"),
                proc: root.join("proc"),
                dev: root.join("dev"),
                root: root.clone(),
            };
            file("proc/thread-self/mountinfo", &table(own));
            let control = host.check_wc_loaded(&manifest);
            file("proc/thread-self/mountinfo", &table(on_root));
            let checked = host.check_wc_loaded(&manifest);
            std::fs::remove_dir_all(&root).unwrap();
            assert_eq!(
                control,
                Ok(()),
                "premise of {name}: under a table whose records each parse and carry an ID of their \
                 own, the loaded modules pass"
            );
            assert_eq!(
                checked,
                Err(WcError::Loaded(refused.to_owned())),
                "premise of {name}: the same records with the root record's ID on the tmpfs record \
                 fail the table's check, and the loaded check refuses"
            );
            let error = BindError::Wc(checked.expect_err("the refusal the premise holds"));
            let lines = bind_lines(&error, row.arguments, row.given.then_some(&manifest));
            let first = format!("kestrike-bind: Wc(Loaded(\"{refused}\"))");
            assert_slip(&lines, &first, row.cause.as_slice(), &[]);
            let said = lines[2].strip_prefix("kestrike-bind: remedy: ");
            let said = said.unwrap_or_else(|| panic!("{name}: {lines:#?}"));
            let (place, stands) = match row.starts {
                true => ("does not start with", said.starts_with(row.remedy)),
                false => ("lacks", said.contains(row.remedy)),
            };
            assert!(
                stands,
                "{name}: the remedy {place} {:?}: {said}",
                row.remedy
            );
        }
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
                "install the approving deployment's file of vfio, whose SHA-256 and srcversion match its line, at /lib/vfio.ko",
                "the manifest the approving deployment wrote",
            ],
        );
        let set = [
            "one of these holds: the mount table cannot be read or fails its check; the IOMMU class /sys/class/iommu or /sys/module/vfio/parameters/enable_unsafe_noiommu_mode could not be read; the host has no guest IOMMU, and that parameter is not Y",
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
                &[
                    "where a mount covers one of those entries or the mount table cannot be read or fails its check, run kestrike-bind in the host's own mount namespace; otherwise load vfio-pci where it is not loaded",
                    "a change of /sys/module/vfio/parameters/enable_unsafe_noiommu_mode waits until every binding of this host is released: on a host with a guest IOMMU whose parameter reads Y, set it to N",
                    "only where the host stands on the no-IOMMU allowlist",
                ],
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
        // The same command with the unspecified address behind its peers: the cause is the count's alone.
        args.extend(["--peer", "0.0.0.0"]);
        let lines = bind_lines(&BindError::Request, &request(&args), None);
        assert_slip(
            &lines,
            "kestrike-bind: Request",
            &["gives 65537 --peer addresses, more than 65535"],
            &["give at most 65535 --peer addresses"],
        );
        assert!(!lines[1].contains("no single station"), "{lines:#?}");
        let few = bind_request(&[]);
        assert_eq!(
            bind_lines(&BindError::Request, &few, None),
            ["kestrike-bind: Request"]
        );
        let eni = ["--wc-manifest", MANIFEST, "--eni", "eni-0123456789abcdef0"];
        let toward = |peers: &[&str]| {
            let mut args = eni.to_vec();
            args.extend(peers.iter().flat_map(|peer| ["--peer", *peer]));
            bind_lines(&BindError::Request, &request(&args), None)
        };
        // 0.0.0.0 is the unspecified address and 224.0.0.1 a multicast address; 10.0.0.2 and 10.0.2.7 each
        // name one station.
        let lines = toward(&["10.0.0.2", "0.0.0.0", "224.0.0.1"]);
        assert_slip(
            &lines,
            "kestrike-bind: Request",
            &["the --peer addresses 0.0.0.0, 224.0.0.1 name no single station"],
            &["give each --peer the IPv4 address of one peer's interface"],
        );
        assert!(!lines[1].contains("10.0.0.2"), "{lines:#?}");
        assert_eq!(
            toward(&["10.0.0.2", "10.0.2.7"]),
            ["kestrike-bind: Request"]
        );
        // Ten addresses of the four classes, two of them given twice: the cause names each once, in the
        // order of its first place, the first eight of them with the count of the other two.
        let crowd = [
            "224.0.0.1",
            "10.0.0.2",
            "0.0.0.0",
            "224.0.0.1",
            "127.0.0.1",
            "239.1.2.3",
            "255.255.255.255",
            "224.0.0.2",
            "224.0.0.3",
            "0.0.0.0",
            "224.0.0.4",
            "224.0.0.5",
            "224.0.0.6",
        ];
        assert_slip(
            &toward(&crowd),
            "kestrike-bind: Request",
            &[
                "the --peer addresses 224.0.0.1, 0.0.0.0, 127.0.0.1, 239.1.2.3, 255.255.255.255, 224.0.0.2, 224.0.0.3, 224.0.0.4, and 2 more name no single station",
            ],
            &["give each --peer the IPv4 address of one peer's interface"],
        );
    }

    #[test]
    fn every_line_that_names_a_state_directory_shows_each_byte_outside_printable_ascii_escaped() {
        const ODD: &str = "/run/k\u{e9}b\u{a0}";
        const OTHER: &str = "/run/o\u{200b}";
        let release = request(&["--release", "--state-dir", ODD, "--other-state-dir", OTHER]);
        let bind = request(&[
            "--wc-manifest",
            MANIFEST,
            "--volume",
            VOLUME,
            "--state-dir",
            ODD,
            "--other-state-dir",
            OTHER,
        ]);
        let other_owner = BindError::OtherOwner {
            bdf: "0000:00:1f.0".to_owned(),
            state_dir: OTHER.into(),
            record: OtherRecord::Running,
        };
        let changed = BindError::RecordChanged {
            state_dir: OTHER.into(),
        };
        let absent = BindError::Mappings(MappingsError::Io(io::ErrorKind::NotFound.into()));
        let refused = refused_at(ODD, StateDirFault::Untrusted(PathFault::Owner(7)));
        let printed = [
            bind_lines(&already_bound(&bind), &bind, None),
            bind_lines(&other_owner, &bind, None),
            bind_lines(&changed, &bind, None),
            bind_lines(&absent, &release, None),
            bind_lines(&BindError::Mappings(MappingsError::Version), &release, None),
            printed(
                format!("kestrike-bind: {refused}"),
                state_dir_slip(Path::new(ODD), true, &refused),
            ),
        ];
        let raw: Vec<&String> = (printed.iter().flatten())
            .filter(|line| !line.bytes().all(|byte| (b' '..=b'~').contains(&byte)))
            .collect();
        assert_eq!(
            raw,
            Vec::<&String>::new(),
            "the lines that hold a byte outside printable ASCII"
        );
        let odd = r"/run/k\xc3\xa9b\xc2\xa0";
        let other = r"/run/o\xe2\x80\x8b";
        let holds = |lines: &[String], line: usize, words: String| lines[line].contains(&words);
        let named = [
            holds(&printed[0], 0, format!("exists in \"{odd}\"")),
            holds(&printed[0], 1, format!("stands at {odd}/mappings")),
            holds(&printed[1], 0, format!("state_dir: \"{other}\"")),
            holds(&printed[2], 0, format!("state_dir: \"{other}\"")),
            holds(
                &printed[3],
                1,
                format!("the state directory {odd} holds no record"),
            ),
            holds(&printed[3], 1, other.to_owned()),
            holds(&printed[4], 1, format!("the record {odd}/mappings")),
            holds(
                &printed[5],
                0,
                format!("kestrike-bind: {odd} must be root's"),
            ),
            holds(
                &printed[5],
                1,
                format!("the state directory {odd} is owned by user 7"),
            ),
        ];
        assert_eq!(
            named, [true; 9],
            "each line names its directory by its escaped bytes: {printed:#?}"
        );
    }

    #[test]
    fn already_bound_answers_a_live_binding_a_wrong_directory_and_an_earlier_boot() {
        let arguments = bind_request(&["--other-state-dir", "/run/b"]);
        let lines = bind_lines(&already_bound(&arguments), &arguments, None);
        assert_slip(
            &lines,
            "kestrike-bind: AlreadyBound: a mappings record exists in \"/run/kb\"; the requested bind of volume \"vol-0123456789abcdef0\" was not performed",
            &[
                "an entry other than a symbolic link stands at /run/kb/mappings",
                "neither its contents nor its boot",
            ],
            &[
                "a release of a record of this boot restores every device the record names, except a device whose PCI function has left the host, which it skips, so compare the record with the devices this bind meant, as RB-bind-volume step 3 states for a volume of kind ebs and with the owner of the host's bindings for any other bind",
                "keep every other bind, release and client start off the directory from that compare until the release takes its lock",
                "where the record names those devices and no other and their dataplane has stopped, release it with kestrike-bind --release --state-dir /run/kb --other-state-dir /run/b, and with --other-state-dir for each other owner's state directory that this command did not give;",
                "make a release or a bind below only where no hosted client ran on this boot of the host, as the Entry conditions of RB-bind-volume ask ahead of each, and where one ran or that cannot be shown, release nothing, leave the file in place and escalate with this output to the owner of the host's bindings;",
                "that this command did not give; where the record's volume was detached from the instance inside this boot, give that release --volume with that volume's ID and --detached as well, so that it writes to no controller that stands at the recorded address; where it records a binding of an earlier boot",
                "where it records a binding of an earlier boot of this instance, as a reboot leaves it in a state directory that it keeps, and names the devices of this bind, run this bind with --earlier-boot, which binds each device where it stands over that record; where such a record names other devices, run that same release, which clears the record where each device it names is on its kernel driver and prints cleared the record of the earlier boot, and run this bind again; where the volume of such a record was detached from the instance and stays detached, give that release --volume with that volume's ID and --detached, which clears the record where no PCI function stands at the recorded address and no controller on nvme carries the recorded serial; where this bind belongs to another directory",
                "where this bind belongs to another directory, give that one as --state-dir",
                "where that release refuses the record, or where the record, the binding or its stop cannot be confirmed, escalate",
            ],
        );
        assert!(
            !lines[2].contains("Mappings(Boot)"),
            "the remedy sends a record of an earlier boot to the release and to no escalation: {lines:#?}"
        );
        let at = |words: &str| {
            let found = lines[2].find(words);
            found.unwrap_or_else(|| panic!("the remedy lacks {words:?}: {lines:#?}"))
        };
        let rule = at("no hosted client ran on this boot of the host");
        for act in [
            "kestrike-bind --release",
            "run that same release",
            "run this bind again",
        ] {
            assert!(
                rule < at(act),
                "the rule that bars a release and a bind stands ahead of {act:?}: {lines:#?}"
            );
        }
        for ahead in [
            "compare the record with the devices this bind meant",
            "keep every other bind, release and client start off the directory",
        ] {
            assert!(
                at(ahead) < at("kestrike-bind --release"),
                "{ahead:?} stands ahead of the release command: {lines:#?}"
            );
        }
        assert_eq!(
            lines[2].matches("kestrike-bind --release").count(),
            1,
            "one release command answers both boots: {lines:#?}"
        );
        for word in ["remove", "delete", "rm ", "unlink"] {
            assert!(!lines[2].contains(word), "{word}: {lines:#?}");
        }
        let spaced = request(&[
            "--wc-manifest",
            MANIFEST,
            "--volume",
            VOLUME,
            "--state-dir",
            "/run/k b",
            "--other-state-dir",
            "/run/it's",
        ]);
        let lines = bind_lines(&already_bound(&spaced), &spaced, None);
        assert!(
            lines[2].contains(
                r"--release --state-dir '/run/k b' --other-state-dir '/run/it'\''s', and with --other-state-dir for each other owner's state directory that this command did not give;"
            ),
            "{lines:#?}"
        );
        let alone = bind_request(&[]);
        let lines = bind_lines(&already_bound(&alone), &alone, None);
        assert!(
            lines[2].contains(
                "release it with kestrike-bind --release --state-dir /run/kb, and with --other-state-dir for each other owner's state directory that this command did not give;"
            ),
            "a bind that gave no --other-state-dir: {lines:#?}"
        );
    }

    #[test]
    fn a_directory_with_a_control_character_prints_no_release_command() {
        let reuse = "kestrike-bind --release and the same --state-dir and --other-state-dir \
                     arguments this command gave";
        let paths = [
            ("/run/a\tb", "/run/b"),
            ("/run/kb", "/run/b\rc"),
            ("/run/k\u{7f}b", "/run/b"),
            ("/run/kb", "/run/b\u{85}c"),
        ];
        for (state, other) in paths {
            let arguments = request(&[
                "--wc-manifest",
                MANIFEST,
                "--volume",
                VOLUME,
                "--state-dir",
                state,
                "--other-state-dir",
                other,
            ]);
            let lines = bind_lines(&already_bound(&arguments), &arguments, None);
            assert_eq!(lines.len(), 3, "{state:?} {other:?}: {lines:#?}");
            assert!(lines[2].contains(reuse), "{state:?} {other:?}: {lines:#?}");
            assert!(
                lines[2].contains(&format!("{reuse}, and with --other-state-dir for each other owner's state directory that this command did not give;")),
                "{state:?} {other:?}: {lines:#?}"
            );
            assert!(
                !lines[2].contains("--release --state-dir"),
                "{state:?} {other:?}: {lines:#?}"
            );
        }
        let relative = "kestrike-bind --release and the same --state-dir and --other-state-dir \
                        arguments this command gave, from the working directory this command ran in";
        for (state, other) in [("state", "/run/b"), ("/run/kb", "b/state")] {
            let arguments = request(&[
                "--wc-manifest",
                MANIFEST,
                "--volume",
                VOLUME,
                "--state-dir",
                state,
                "--other-state-dir",
                other,
            ]);
            let lines = bind_lines(&already_bound(&arguments), &arguments, None);
            assert_eq!(lines.len(), 3, "{state:?} {other:?}: {lines:#?}");
            assert!(
                lines[2].contains(relative),
                "{state:?} {other:?}: {lines:#?}"
            );
            assert!(
                !lines[2].contains("--release --state-dir"),
                "{state:?} {other:?}: {lines:#?}"
            );
        }
        let named =
            "b/state, each relative one read from the working directory this command ran in";
        let beside = bind_request(&["--other-state-dir", "b/state"]);
        let not_found = BindError::Identity(IdentityError::NotFound);
        let lines = bind_lines(&not_found, &beside, None);
        assert!(
            lines[2].contains(&format!("as --other-state-dir: {named}")),
            "{lines:#?}"
        );
        let version = BindError::Mappings(MappingsError::Version);
        let lines = bind_lines(&version, &beside, None);
        assert!(lines[1].ends_with(&format!(": {named}")), "{lines:#?}");
    }

    #[test]
    fn an_absent_record_or_directory_names_the_state_directory_and_the_others() {
        let absent = || BindError::Mappings(MappingsError::Io(io::ErrorKind::NotFound.into()));
        let first = "kestrike-bind: Mappings(Io(Kind(NotFound))): entity not found";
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
    fn an_other_state_directory_on_a_refused_or_an_unread_type_prints_the_state_directory_s_line() {
        let other = ["--other-state-dir", "/run/b"];
        let served = StateDirFault::Untrusted(PathFault::FileSystem(0x6573_5546));
        let served = BindError::Mappings(MappingsError::Io(refused_at("/run/b", served)));
        let remedy = [
            "give each --other-state-dir another owner's state directory",
            "escalate with this output to the owner of the host's bindings",
        ];
        for arguments in [bind_request(&other), release_request(&other)] {
            assert_slip(
                &bind_lines(&served, &arguments, None),
                "kestrike-bind: /run/b must be root's or the owner's, writable by them alone, on a local file system type",
                &[
                    "the --other-state-dir /run/b stands on a file system of type 0x65735546",
                    "tmpfs, ext2/3/4, XFS, Btrfs, F2FS, bcachefs and overlayfs alone",
                ],
                &remedy,
            );
        }
        let unread = io::Error::from_raw_os_error(libc::EIO);
        let odd = {
            use std::os::unix::ffi::OsStringExt as _;
            std::ffi::OsString::from_vec(b"/run/b\n\xff".to_vec())
        };
        let first = format!("kestrike-bind: /run/b\\n\\xff: {unread}");
        let cause = format!(
            "the file system type of the --other-state-dir /run/b\\n\\xff was not read: {unread}"
        );
        let unread = StateDirFault::Unexamined(PathFault::Unread, unread);
        let unread = StateDirRefusal::new(PathBuf::from(&odd), unread);
        let unread = BindError::Mappings(MappingsError::Io(unread.into()));
        let bind = ["--wc-manifest", MANIFEST, "--volume", VOLUME];
        for action in [&bind[..], &["--release"][..]] {
            let words = action
                .iter()
                .chain(&["--state-dir", STATE, "--other-state-dir"]);
            let words = words.map(std::ffi::OsString::from).chain([odd.clone()]);
            let arguments = devices(words).expect("premise: a valid request");
            assert_slip(
                &bind_lines(&unread, &arguments, None),
                &first,
                &[&cause],
                &remedy,
            );
        }
    }

    #[test]
    fn a_record_or_another_owner_s_directory_that_fails_the_rule_of_owner_names_its_file_and_act() {
        let other = ["--other-state-dir", "/run/b"];
        let unruled = |path: &str, mode| {
            let (path, owner) = (PathBuf::from(path), 1000);
            BindError::Mappings(MappingsError::Io(Unruled { path, owner, mode }.into()))
        };
        let reads = [
            "change neither its owner nor its mode and edit no line of it",
            "read its owner, its mode and its times with stat",
            "escalate with this output to the owner of the host's bindings with that read",
        ];
        let own = format!("{STATE}/mappings");
        let first = format!(
            "kestrike-bind: Mappings(Io(Custom {{ kind: InvalidData, error: Unruled {{ path: \"{own}\", owner: 1000, mode: 0666 }} }})): the mappings record \"{own}\" is user 1000's, with mode 0666: the tool acts on a record that root or its state directory's owner owns and no other user can write"
        );
        assert_slip(
            &bind_lines(&unruled(&own, 0o666), &release_request(&other), None),
            &first,
            &[
                &format!("the record {own} is user 1000's, with mode 0666"),
                "the tool wrote no driver file, changed no address and no route, and left the record as it stands",
            ],
            &[&reads[..], &["make no release from this record"]].concat(),
        );
        for arguments in [bind_request(&other), release_request(&other)] {
            let lines = bind_lines(&unruled("/run/b/mappings", 0o620), &arguments, None);
            assert_slip(
                &lines,
                &lines[0],
                &[
                    "the mappings record /run/b/mappings of an --other-state-dir is user 1000's, with mode 0620",
                    "the tool read no device as free or as held from it",
                ],
                &[
                    &reads[..],
                    &["make no bind and no release beside that record"],
                ]
                .concat(),
            );
            assert!(lines[0].contains("mode: 0620"), "{lines:#?}");
        }
        let rows = [
            (
                PathFault::Writable(0o775),
                (1000, 0o775),
                "the --other-state-dir /run/b is user 1000's, with mode 0775, so its group or other users can write it",
            ),
            (
                PathFault::Overflow(65534),
                (65534, 0o700),
                "the --other-state-dir /run/b is user 65534's, with mode 0700, and that user is the kernel's overflow user ID",
            ),
        ];
        for (fault, (owner, mode), cause) in rows {
            let refused = StateDirRefusal::new("/run/b".into(), StateDirFault::Untrusted(fault));
            let refused = io::Error::from(refused.held_by(owner, mode));
            let refused = BindError::Mappings(MappingsError::Io(refused));
            assert_slip(
                &bind_lines(&refused, &release_request(&other), None),
                "kestrike-bind: /run/b must be root's or the owner's, writable by them alone, on a local file system type",
                &[cause, "its user is the directory's owner"],
                &[
                    "change neither its owner nor its mode and no entry at it",
                    "make no bind and no release beside it",
                    "ls -lan of the directory",
                    "its record was not read",
                ],
            );
        }
    }

    /// A release that names its volume or its record's identity and meets a record of another format
    /// could not compare it with that record, its own or another owner's behind a compare that passed.
    /// Its remedy leaves each record in place and escalates, with and without other directories,
    /// since either directory's record can raise the refusal. It sends nobody to another build's
    /// release: that build knows no expected volume, so its release would restore or clear a
    /// record that no request compared. It ends with the words that forbid a bind, an install, a
    /// reset and another state directory, which the remedy it replaces forbids behind either
    /// refusal, so the escalation is the one act it leaves. The row of a record whose one format
    /// line names another
    /// format is the one whose remedy names that build's release where the release named no
    /// volume, so a remedy chosen on `Version` alone fails it. Over that record the cause keeps
    /// both formats and the record's first line, and the remedy is held whole: a record whose first
    /// line states a format gives the refusal's own remedy the check of a build that writes it, and
    /// the remedy of a named release ends without one.
    #[test]
    fn a_named_release_over_a_record_of_another_format_is_sent_to_no_other_build_s_release() {
        let other = BindError::Mappings(MappingsError::OtherVersion {
            record: 3,
            build: 5,
        });
        let rows = [
            (
                &BindError::Mappings(MappingsError::Version),
                "kestrike-bind: Mappings(Version)",
                "holds no format= line of a format this build reads",
            ),
            (
                &other,
                "kestrike-bind: Mappings(OtherVersion { record: 3, build: 5 })",
                "holds mappings format 3 in its format= line, and this build reads formats 4 to 5 \
                 and writes format 5",
            ),
        ];
        let alone = ["--volume", VOLUME];
        let beside = ["--volume", VOLUME, "--other-state-dir", "/run/b"];
        let eni = ["--record", "eni.id=eni-0123456789abcdef0"];
        let whole = ["--record", WHOLE, "--other-state-dir", "/run/b"];
        let volume =
            "this build could not compare a volume from the record whose format it refused";
        let identity = "this build could not compare the identity that this release names with \
                        the record whose format it refused";
        let named = [
            (&alone[..], volume),
            (&beside[..], volume),
            (&eni[..], identity),
            (&whole[..], identity),
        ];
        let forbids = "; this line clears no release and no bind: make no bind, install nothing, run \
                       no reset and take no other state directory to get past it";
        let mut bare = Vec::new();
        for (refused, first, cause) in rows {
            for (extra, uncompared) in named {
                let lines = bind_lines(refused, &release_request(extra), None);
                assert_slip(
                    &lines,
                    first,
                    &[cause],
                    &[
                        uncompared,
                        "leave each record in place, run no release of it with this build or with another",
                        "escalate with this output to the owner of the host's bindings",
                    ],
                );
                for word in ["that build", "the release is the act of"] {
                    assert!(
                        !lines[2].contains(word),
                        "{first}, {extra:?}, {word:?}: {}",
                        lines[2]
                    );
                }
                if !lines[2].ends_with(forbids) {
                    bare.push((first, extra));
                }
            }
        }
        assert!(
            bare.is_empty(),
            "each of these remedies of a named release ends without the words that forbid a bind, \
             an install, a reset and another state directory: {bare:#?}"
        );
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let above = base.join(format!(
            "kestrike-bind-named-release-{}",
            std::process::id()
        ));
        // A name with a byte outside printable ASCII: each mention of the record prints it escaped.
        let state = above.join("kb \u{a0}");
        for made in [&above, &state] {
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(made)
                .expect("premise: a fresh directory of this case");
        }
        let record = state.join("mappings");
        std::fs::write(&record, "format=3\ninstance=i-0\n").unwrap();
        let words = ["--release", "--volume", VOLUME, "--state-dir"];
        let named = devices(
            (words.into_iter().map(OsString::from)).chain([state.clone().into_os_string()]),
        )
        .expect("premise: a valid request");
        let lines = bind_lines(&other, &named, None);
        std::fs::remove_dir_all(&above).unwrap();
        let record = escaped_path(&record).to_string();
        assert!(record.ends_with("/kb \\xc2\\xa0/mappings"), "{record}");
        assert_eq!(
            lines[1],
            format!(
                "kestrike-bind: cause: the record {record} holds mappings format 3 in its format= \
                 line, and this build reads formats 4 to 5 and writes format 5: the first line of {record} \
                 states format 3 at a later read with no lock held, and this build writes format 5"
            )
        );
        assert_eq!(
            lines[2..],
            [
                "kestrike-bind: remedy: this build could not compare a volume from the record whose \
              format it refused: leave each record in place, run no release of it with this build \
              or with another, and escalate with this output to the owner of the host's bindings; \
              this line clears no release and no bind: make no bind, install nothing, run no reset \
              and take no other state directory to get past it"
            ],
            "the whole remedy over a record whose first line states a format, as the last line: \
             no check of a build stands behind it"
        );
    }

    /// A bind with `--earlier-boot` reads the record as a release does, and it names a volume, the
    /// one it binds. Behind a record of another format its remedy is the bind's own, with and
    /// without other directories: it holds none of the words of the remedy of a release that named
    /// its volume. A remedy chosen by "the command reads the record and names a volume"
    /// prints those words for this bind.
    #[test]
    fn a_bind_over_an_earlier_boot_s_record_of_another_format_is_not_told_a_release_compared_no_volume()
     {
        let rows = [
            (
                BindError::Mappings(MappingsError::Version),
                "make no release and no bind over it with any build",
            ),
            (
                BindError::Mappings(MappingsError::OtherVersion {
                    record: 3,
                    build: 5,
                }),
                "state what wrote it",
            ),
        ];
        let alone = ["--earlier-boot"];
        let beside = ["--earlier-boot", "--other-state-dir", "/run/b"];
        for (refused, own) in &rows {
            for extra in [&alone[..], &beside[..]] {
                let lines = bind_lines(refused, &bind_request(extra), None);
                assert_eq!(lines.len(), 3, "{refused}, {extra:?}: {lines:#?}");
                assert!(
                    lines[2].contains(own) && !lines[2].contains("could not compare a volume"),
                    "{refused}, {extra:?}: {}",
                    lines[2]
                );
            }
        }
    }

    #[test]
    fn a_record_of_another_format_instance_or_boot_names_the_record_and_leaves_it_in_place() {
        let others = ["--other-state-dir", "/run/b", "--other-state-dir", "/run/c"];
        let version = || BindError::Mappings(MappingsError::Version);
        let first = "kestrike-bind: Mappings(Version)";
        let escalate = "make no release and no bind over it with any build, run no reset and take no other state directory to get past it, and escalate with this output to the owner of the host's bindings";
        let unnamed = "a record that holds no one format= line naming a format names no build that can take it";
        let own = bind_lines(&version(), &release_request(&[]), None);
        assert_slip(
            &own,
            first,
            &["the record /run/kb/mappings holds no format= line of a format this build reads"],
            &["leave each record in place", escalate, unnamed],
        );
        let either = bind_lines(&version(), &release_request(&others), None);
        assert_slip(
            &either,
            first,
            &[
                "the record /run/kb/mappings, or the mappings record of an --other-state-dir \
                 (/run/b, /run/c), holds no format= line of a format this build reads",
            ],
            &["leave each record in place", escalate, unnamed],
        );
        let bound = bind_lines(&version(), &bind_request(&others), None);
        assert_slip(
            &bound,
            first,
            &[
                "the mappings record of an --other-state-dir holds no format= line of a format \
                 this build reads: /run/b, /run/c",
            ],
            &["leave each record in place", escalate, unnamed],
        );
        for lines in [&own, &either, &bound] {
            assert!(!lines[2].contains("released with that build"), "{lines:#?}");
            assert!(!lines[2].contains("--release"), "{lines:#?}");
        }
        assert!(!bound[1].contains("/run/kb/mappings"), "{bound:#?}");
        assert_eq!(bind_lines(&version(), &bind_request(&[]), None), [first]);
        let step = || {
            BindError::Mappings(MappingsError::OtherVersion {
                record: 3,
                build: 5,
            })
        };
        let first = "kestrike-bind: Mappings(OtherVersion { record: 3, build: 5 })";
        let formats = "holds mappings format 3 in its format= line, and this build reads formats 4 to 5 and writes format 5";
        let withheld = "this line clears no release and no bind: run no reset and take no other state directory to get past it; step 9 of RB-wave states when the host crosses and when it is withheld, as on a boot on which a hosted client ran; this build did not write the record, and that step withholds a host whose installed build is not the writer: release nothing, install nothing and escalate with this output and a listing of the state directory to the owner of the host's bindings; within that step the release is the act of the build that wrote the record, and the escalation rules whether that build is installed again";
        let one = format!(
            "kestrike-bind: remedy: leave the record /run/kb/mappings in place and have the binding's owner state what wrote it; {withheld}"
        );
        let each = format!(
            "kestrike-bind: remedy: leave each record in place and have each binding's owner state what wrote it; {withheld}"
        );
        let beside: Vec<&str> = [&["--earlier-boot"][..], &others[..]].concat();
        let readers = [
            (release_request(&[]), &one, "the record /run/kb/mappings "),
            (
                bind_request(&["--earlier-boot"]),
                &one,
                "the record /run/kb/mappings ",
            ),
            (
                release_request(&others),
                &each,
                "the record /run/kb/mappings, or the mappings record of an --other-state-dir (/run/b, /run/c), ",
            ),
            (
                bind_request(&beside),
                &each,
                "the record /run/kb/mappings, or the mappings record of an --other-state-dir (/run/b, /run/c), ",
            ),
        ];
        for (asked, remedy, record) in &readers {
            let lines = bind_lines(&step(), asked, None);
            assert_slip(&lines, first, &[&format!("{record}{formats}")], &[]);
            assert_eq!(&lines[2], *remedy, "{lines:#?}");
            for act in ["--release", "released with", "its dataplane has stopped"] {
                assert!(!lines[2].contains(act), "{act}: {lines:#?}");
            }
        }
        let bound = bind_lines(&step(), &bind_request(&others), None);
        assert_slip(
            &bound,
            first,
            &[&format!(
                "the mappings record of an --other-state-dir {formats}: /run/b, /run/c"
            )],
            &[
                "leave the record in place and have the owner of that --other-state-dir state what wrote it",
                "this line clears no release and no bind: run no reset and take no other state directory to get past it; step 9 of RB-wave states when the host crosses and when it is withheld, as on a boot on which a hosted client ran, and it crosses one state directory, so a host on which another owner's directory holds a mappings record, as one holds a record of mappings format 3 here, has no crossing by it",
                "make no bind and no release, withhold the host and escalate with this output to the owner of the host's bindings",
            ],
        );
        for road in ["--release", "run again", "released with that build"] {
            assert!(!bound[2].contains(road), "{road}: {bound:#?}");
        }
        assert_eq!(bind_lines(&step(), &bind_request(&[]), None), [first]);
        let instance = BindError::Mappings(MappingsError::Instance);
        let instance = bind_lines(&instance, &release_request(&[]), None);
        assert_slip(
            &instance,
            "kestrike-bind: Mappings(Instance)",
            &[
                "the record /run/kb/mappings holds another instance ID than \
                 /sys/devices/virtual/dmi/id/board_asset_tag reads on this host, as a record \
                 written on another instance does",
            ],
            &[
                "where the binding meant belongs to another directory, give that one as --state-dir",
                "escalate with this output to the owner of the host's bindings",
                "leave the record /run/kb/mappings in place",
            ],
        );
        let earlier = "the record /run/kb/mappings holds another boot ID than \
                       /proc/sys/kernel/random/boot_id reads, as a bind of an earlier boot of this \
                       instance leaves it in a state directory that a reboot keeps";
        let kept = [
            "where the binding meant belongs to another directory, give that one as --state-dir",
            "escalate with this output to the owner of the host's bindings",
            "leave the record /run/kb/mappings in place",
        ];
        let device = |bdf: &str, kernel, pci, driver: Option<Option<&str>>| {
            BindError::EarlierBoot(EarlierBoot::Device {
                bdf: bdf.into(),
                kernel,
                recorded: kernel.into(),
                pci,
                driver: driver.map(|driver| driver.map(str::to_owned)),
            })
        };
        let on_vfio = device(
            "0000:00:1f.0",
            "nvme",
            Some((0x1d0f, 0x8061)),
            Some(Some("vfio-pci")),
        );
        let boot = bind_lines(&on_vfio, &release_request(&others), None);
        assert_slip(
            &boot,
            "kestrike-bind: Mappings(Boot)",
            &[
                earlier,
                "a release clears such a record only where each device it names holds a PCI pair \
                 the record admits and is on its kernel driver, which the record names as its \
                 original driver",
                "for the device at 0000:00:1f.0 the release read the PCI pair 1d0f:8061 and the \
                 driver vfio-pci, the record names the original driver nvme, and the clear needs \
                 nvme",
            ],
            &kept,
        );
        let pair = "the three drivers agree, so the fact that failed is the PCI pair";
        assert!(!boot[1].contains(pair), "{boot:#?}");
        let other_pair = device(
            "0000:00:1f.0",
            "nvme",
            Some((0x1d0f, 0x0065)),
            Some(Some("nvme")),
        );
        let other_pair = bind_lines(&other_pair, &release_request(&[]), None);
        assert_slip(
            &other_pair,
            "kestrike-bind: Mappings(Boot)",
            &[
                "for the device at 0000:00:1f.0 the release read the PCI pair 1d0f:0065 and the \
                 driver nvme, the record names the original driver nvme, and the clear needs \
                 nvme; the three drivers agree, so the fact that failed is the PCI pair, which is \
                 none the record admits for that device",
            ],
            &kept,
        );
        let unbound = device("0000:00:06.0", "ena", Some((0x1d0f, 0xec20)), Some(None));
        let unbound = bind_lines(&unbound, &release_request(&[]), None);
        assert_slip(
            &unbound,
            "kestrike-bind: Mappings(Boot)",
            &[
                "for the device at 0000:00:06.0 the release read the PCI pair 1d0f:ec20 and no \
                 driver, the record names the original driver ena, and the clear needs ena",
            ],
            &kept,
        );
        let unread = device("0000:00:1f.0", "nvme", None, None);
        let unread = bind_lines(&unread, &release_request(&[]), None);
        assert_slip(
            &unread,
            "kestrike-bind: Mappings(Boot)",
            &[
                "for the device at 0000:00:1f.0 the release read no PCI pair that could be read \
                 and a driver link that could not be read, the record names the original driver \
                 nvme, and the clear needs nvme",
            ],
            &kept,
        );
        let told = "where the record's volume was detached from the instance and stays detached, \
                    give this release --volume with that volume's ID and --detached, which clears \
                    the record where no PCI function stands at the recorded address and no \
                    controller on nvme carries the recorded serial; where that volume is \
                    attached to the instance and stands at another address, a bind with \
                    --earlier-boot, this directory, each device that the record names and \
                    --other-state-dir for each other owner's state directory binds it where it \
                    stands over this record: that is another act and needs an approval of its own; \
                    where the binding meant";
        assert!(unread[2].contains(told), "{unread:#?}");
        let named = device("0000:00:1f.0", "nvme", None, None);
        let named = bind_lines(&named, &release_request(&["--record", WHOLE]), None);
        let whole = "stays detached, a release of a detached volume compares the volume alone and \
                     no ENI: it is another release and needs an approval of its own; stop here and \
                     escalate; where that volume is attached";
        assert!(named[2].contains(whole), "{named:#?}");
        assert!(!named[2].contains("--detached"), "{named:#?}");
        let detached = release_request(&["--volume", VOLUME, "--detached"]);
        let empty = || device("0000:00:1f.0", "nvme", None, None);
        let again = bind_lines(&empty(), &detached, None);
        assert!(!again[2].contains("--detached"), "{again:#?}");
        let interface = device("0000:00:06.0", "ena", None, None);
        let interface = bind_lines(&interface, &release_request(&[]), None);
        assert!(!interface[2].contains("--detached"), "{interface:#?}");
        let stands = BindError::EarlierBoot(EarlierBoot::Serial {
            bdf: "0000:00:1f.0".into(),
            found: Ok("0000:00:1d.0".into()),
        });
        assert_slip(
            &bind_lines(&stands, &detached, None),
            "kestrike-bind: Mappings(Boot)",
            &[
                earlier,
                "a release clears such a record only where each device it names is on its kernel \
                 driver, or, behind --detached, where the controller's PCI function has left the \
                 host and no controller on nvme carries the recorded serial: no PCI function \
                 stands at the recorded address 0000:00:1f.0, and the controller at 0000:00:1d.0 \
                 carries the recorded serial",
            ],
            &[
                "the volume stands on this host, so it is not detached: where it is to be bound \
                 again, bind it again with --earlier-boot, this directory, each device that \
                 the record names and --other-state-dir for each other owner's state \
                 directory, which binds it where it stands over this record; otherwise \
                 escalate with this output to the owner of the host's bindings, and leave the \
                 record /run/kb/mappings in place",
            ],
        );
        let unlisted = BindError::EarlierBoot(EarlierBoot::Serial {
            bdf: "0000:00:1f.0".into(),
            found: Err(IdentityError::Unverifiable("controllers")),
        });
        assert_slip(
            &bind_lines(&unlisted, &detached, None),
            "kestrike-bind: Mappings(Boot)",
            &[
                "no PCI function stands at the recorded address 0000:00:1f.0, and the look for a \
                 controller of the recorded serial ended with identity: unverifiable \
                 what=controllers, which does not show that no controller on nvme carries it",
            ],
            &kept,
        );
        let listless = BindError::EarlierBoot(EarlierBoot::Serial {
            bdf: "0000:00:1f.0".into(),
            found: Err(IdentityError::Namespaces(0)),
        });
        assert_slip(
            &bind_lines(&listless, &detached, None),
            "kestrike-bind: Mappings(Boot)",
            &[
                "no PCI function stands at the recorded address 0000:00:1f.0, and a controller \
                 of this host carries the recorded serial, and the look for it ended with \
                 identity: namespaces count=0",
            ],
            &kept,
        );
        let renamed = BindError::EarlierBoot(EarlierBoot::Device {
            bdf: "0000:00:1f.0".into(),
            kernel: "nvme",
            recorded: "pci\nstub".into(),
            pci: Some((0x1d0f, 0x8061)),
            driver: Some(Some("nvme".into())),
        });
        let renamed = bind_lines(&renamed, &release_request(&[]), None);
        assert_slip(
            &renamed,
            "kestrike-bind: Mappings(Boot)",
            &[
                r"the release read the PCI pair 1d0f:8061 and the driver nvme, the record names the original driver pci\nstub, and the clear needs nvme",
            ],
            &kept,
        );
        let form = BindError::EarlierBoot(EarlierBoot::BootId);
        let form = bind_lines(&form, &release_request(&[]), None);
        assert_slip(
            &form,
            "kestrike-bind: Mappings(Boot)",
            &[
                earlier,
                "a release clears such a record only where both IDs have the kernel's form, five \
                 groups of 8, 4, 4, 4 and 12 lowercase hexadecimal digits joined by hyphens: one \
                 of the two has another form",
            ],
            &kept,
        );
        let over = BindError::EarlierBoot(EarlierBoot::BootId);
        let over = bind_lines(&over, &bind_request(&["--earlier-boot"]), None);
        assert_slip(
            &over,
            "kestrike-bind: Mappings(Boot)",
            &[
                "a bind with --earlier-boot binds over such a record only where both IDs have \
                 the kernel's form",
            ],
            &kept,
        );
        let plain = BindError::Mappings(MappingsError::Boot);
        assert_eq!(
            bind_lines(&plain, &release_request(&[]), None),
            ["kestrike-bind: Mappings(Boot)"],
            "the code with no fact of a release's check carries no cause"
        );
        for lines in [
            &own, &either, &bound, &instance, &boot, &unbound, &unread, &renamed, &form,
        ] {
            for word in ["remove", "delete", "rm ", "unlink", "discard"] {
                assert!(!lines[2].contains(word), "{word}: {lines:#?}");
            }
        }
    }

    /// A release that named a volume and read a record of another volume, or of none, prints both
    /// volumes in its first line and its cause, and its remedy leaves the record in place: it names
    /// another `--state-dir` or the escalation, and no volume to name in its place.
    #[test]
    fn a_release_whose_record_names_another_volume_or_none_names_both_and_leaves_the_record_in_place()
     {
        let release = release_request(&["--volume", VOLUME]);
        let remedy = [
            "where the binding meant belongs to another directory, give that one as --state-dir",
            "otherwise escalate with this output to the owner of the host's bindings, and leave the \
             record /run/kb/mappings in place",
        ];
        let rows = [
            (
                Some("vol-0fedcba9876543210"),
                "kestrike-bind: OtherVolume { expected: \"vol-0123456789abcdef0\", recorded: \
                 Some(\"vol-0fedcba9876543210\") }",
                "the record /run/kb/mappings names the volume vol-0fedcba9876543210, and --volume \
                 gave vol-0123456789abcdef0",
            ),
            (
                None,
                "kestrike-bind: OtherVolume { expected: \"vol-0123456789abcdef0\", recorded: None }",
                "the record /run/kb/mappings names no volume, as the record of an ENI alone does, \
                 and --volume gave vol-0123456789abcdef0",
            ),
        ];
        for (recorded, first, cause) in rows {
            let refused = BindError::OtherVolume {
                expected: VOLUME.into(),
                recorded: recorded.map(str::to_owned),
            };
            let lines = bind_lines(&refused, &release, None);
            assert_slip(&lines, first, &[cause], &remedy);
            assert!(!lines[2].contains("--volume"), "{lines:#?}");
        }
    }

    /// A remedy that offers another `--state-dir` keeps the refused directory in the next command: it
    /// names this command's `--state-dir` with `--other-state-dir` and keeps every `--other-state-dir`
    /// the command gave. Each row's directory holds a record, and a command of another directory
    /// holds its devices to that record only where the command lists the directory, so a remedy that
    /// offered the other directory alone drops an owner from the list.
    #[test]
    fn a_remedy_that_offers_another_state_dir_keeps_this_command_s_directory_and_each_other_one() {
        let kept = "name this command's --state-dir with --other-state-dir and keep every \
                    --other-state-dir of this command";
        let meant = "where the binding meant belongs to another directory, give that one as \
                     --state-dir";
        let other = |record| BindError::OtherOwner {
            bdf: "0000:00:1f.0".into(),
            state_dir: "/run/a".into(),
            record,
        };
        let root = |rule| BindError::Root {
            state_dir: "/run/kb".into(),
            rule,
        };
        let beside = ["--other-state-dir", "/run/a"];
        let release = release_request(&beside);
        let volume = release_request(&[&["--volume", VOLUME][..], &beside].concat());
        let identity = release_request(&[&["--record", WHOLE][..], &beside].concat());
        let bind = bind_request(&beside);
        let earlier = bind_request(&[&["--earlier-boot"][..], &beside].concat());
        let rows = [
            (
                "OtherVolume",
                BindError::OtherVolume {
                    expected: VOLUME.into(),
                    recorded: None,
                },
                &volume,
                meant,
            ),
            (
                "OtherIdentity",
                BindError::OtherIdentity {
                    expected: Box::new(RecordIdentity::parse(WHOLE).unwrap()),
                    recorded: Box::new(
                        RecordIdentity::parse("eni.id=eni-0123456789abcdef0").unwrap(),
                    ),
                },
                &identity,
                meant,
            ),
            (
                "EarlierBoot",
                BindError::EarlierBoot(EarlierBoot::BootId),
                &release,
                meant,
            ),
            (
                "Mappings(Instance)",
                BindError::Mappings(MappingsError::Instance),
                &release,
                meant,
            ),
            (
                "OtherOwner over a record of the running boot",
                other(OtherRecord::Running),
                &release,
                meant,
            ),
            (
                "OtherOwner over a record of an earlier boot",
                other(OtherRecord::Named {
                    boot: "6f2a9a1c-0000-4000-8000-000000000001".to_owned(),
                    at: "0000:00:1d.0".to_owned(),
                }),
                &bind,
                meant,
            ),
            (
                "AlreadyBound",
                already_bound(&bind),
                &bind,
                "where this bind belongs to another directory, give that one as --state-dir",
            ),
            (
                "Root(Inside)",
                root(RootRule::Inside),
                &earlier,
                "give a --state-dir outside /run/kb",
            ),
            (
                "Root(FunctionAlone)",
                root(RootRule::FunctionAlone),
                &earlier,
                "give the drive another --state-dir",
            ),
        ];
        let mut bare = Vec::new();
        for (name, refused, arguments, offer) in rows {
            let lines = bind_lines(&refused, arguments, None);
            let remedy = lines.get(2).map_or("", String::as_str);
            if !remedy.contains(&format!("{offer}, {kept}")) {
                bare.push(name);
            }
        }
        assert!(
            bare.is_empty(),
            "each of these remedies offers another --state-dir and does not say, directly behind \
             the offer, to {kept}: {bare:?}"
        );
    }

    const WHOLE: &str =
        "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0,eni.id=eni-0123456789abcdef0";

    #[test]
    fn each_refusal_of_a_release_with_an_identity_names_what_differs_and_leaves_the_record_in_place()
     {
        let release = release_request(&["--record", WHOLE]);
        let remedy = [
            "where the binding meant belongs to another directory, give that one as --state-dir",
            "otherwise escalate with this output to the owner of the host's bindings, and leave the \
             record /run/kb/mappings in place",
        ];
        let alone = "nvme.volume=vol-0fedcba9876543210,nvme.bdf=0000:00:1d.0";
        let other = BindError::OtherIdentity {
            expected: Box::new(RecordIdentity::parse(WHOLE).unwrap()),
            recorded: Box::new(RecordIdentity::parse(alone).unwrap()),
        };
        assert_slip(
            &bind_lines(&other, &release, None),
            &format!(
                "kestrike-bind: OtherIdentity {{ expected: \"{WHOLE}\", recorded: \"{alone}\" }}"
            ),
            &[
                &format!(
                    "the record /run/kb/mappings is the one of {alone}, and --record gave {WHOLE}"
                ),
                "a device that one of the two leaves out makes another record of it",
            ],
            &remedy,
        );
        let remedy = [
            "escalate with this output to the owner of the host's bindings, and leave the record \
             /run/kb/mappings in place",
        ];
        let rows = [
            (
                Some("vfio-pci"),
                Unshown::Recorded("vol0fedcba9876543210".to_owned()),
                "the record states the serial vol0fedcba9876543210 for it, which is not the one of \
                 the record's own volume",
            ),
            (
                Some("nvme"),
                Unshown::At("0000:00:1d.0".to_owned()),
                "the look for the controller of the recorded volume gave the address 0000:00:1d.0",
            ),
            (
                Some("nvme"),
                Unshown::Serial(Some("vol0fedcba9876543210".to_owned())),
                "the controller there shows the serial vol0fedcba9876543210, and the record states \
                 another",
            ),
            (
                Some("nvme"),
                Unshown::Serial(None),
                "no serial could be read of a controller on the PCI function that stands there",
            ),
            (
                Some("nvme"),
                Unshown::Look(IdentityError::NotFound),
                "the look for the controller of the recorded volume ended with identity: not-found",
            ),
            (
                Some("nvme"),
                Unshown::Nothing(Some("vfio-pci".to_owned())),
                "it was read on vfio-pci, where it shows no serial and no MAC, and the record states \
                 no mark for it",
            ),
            (
                None,
                Unshown::Nothing(None),
                "it was read on no driver, where it shows no serial and no MAC, and the record \
                 states no mark for it",
            ),
        ];
        for (driver, shown, read) in rows {
            let state = DeviceState {
                bdf: "0000:00:1f.0".into(),
                driver: driver.map(str::to_owned),
                driver_override: None,
            };
            let first = format!(
                "kestrike-bind: Unidentified(DeviceState {{ bdf: \"0000:00:1f.0\", driver: {driver:?}, \
                 driver_override: None }})"
            );
            let cause = format!(
                "the device at 0000:00:1f.0 is not shown to be the one that the record \
                 /run/kb/mappings names: {read}; no driver file was written"
            );
            let repeats = matches!(shown, Unshown::Nothing(_));
            let refused = BindError::Unidentified { state, shown };
            let lines = bind_lines(&refused, &release, None);
            assert_slip(&lines, &first, &[&cause], &remedy);
            assert_eq!(
                lines[2].contains("for as long as the device is off its kernel driver"),
                repeats,
                "{lines:#?}"
            );
            assert!(!lines[2].contains("another directory"), "{lines:#?}");
        }
    }

    #[test]
    fn record_is_a_word_of_a_release_that_names_each_device_of_its_record_and_nothing_beside_it() {
        let controller = "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0";
        let interface = "eni.id=eni-0123456789abcdef0";
        let moved = format!("{interface},nvme.bdf=0000:00:1f.0,nvme.volume=vol0123456789abcdef0");
        let bare = WHOLE.replace("vol-", "vol");
        for (given, text) in [
            (WHOLE, WHOLE),
            (controller, controller),
            (interface, interface),
            (moved.as_str(), bare.as_str()),
        ] {
            let identity = release_request(&["--record", given]).identity;
            let identity = identity.expect("the release names its record");
            assert_eq!(identity.to_string(), text, "{given}");
        }
        assert_eq!(release_request(&["--volume", VOLUME]).identity, None);
        let malformed = [
            "",
            "nvme.volume=vol-0123456789abcdef0",
            "nvme.bdf=0000:00:1f.0",
            "nvme.bdf=0000:00:1f.0,eni.id=eni-0123456789abcdef0",
            "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1F.0",
            "nvme.volume=vol-0123456789abcdef0,nvme.bdf=00:1f.0",
            "nvme.volume=eni-0123456789abcdef0,nvme.bdf=0000:00:1f.0",
            "eni.id=vol-0123456789abcdef0",
            "eni.id=eni-0123456789abcdef0,eni.id=eni-0123456789abcdef0",
            "eni.id=eni-0123456789abcdef0,",
            "eni.id=eni-0123456789abcdef0,nvme.serial=vol0123456789abcdef0",
            "eni.id = eni-0123456789abcdef0",
            "eni-0123456789abcdef0",
        ];
        for text in malformed {
            assert_eq!(RecordIdentity::parse(text), None, "{text:?}");
        }
        let release = ["--release", "--record", interface];
        let bind = ["--wc-manifest", MANIFEST, "--volume", VOLUME];
        let refused: [&[&str]; 7] = [
            &["--release", "--record", "nvme.bdf=0000:00:1f.0"],
            &["--release", "--record"],
            &[&release[..], &["--record", interface]].concat(),
            &[&release[..], &["--volume", VOLUME]].concat(),
            &[&release[..], &["--eni", "eni-0123456789abcdef0"]].concat(),
            &[&bind[..], &["--record", interface]].concat(),
            &["--move-kept", "--state-dir", STATE, "--record", interface],
        ];
        for words in refused {
            let read = arguments(words.iter().map(OsString::from));
            assert!(read.is_err(), "{words:?}");
        }
        let release = Given {
            release: true,
            record: true,
            ..Given::default()
        };
        assert!(choose_one(&release).is_none(), "the release alone");
        let slips = [
            (
                Given {
                    volume: true,
                    ..release
                },
                "--record came with --volume or --detached",
                "a release of a detached volume compares the volume alone and no ENI: it is another \
                 release and needs an approval of its own; stop here and escalate",
            ),
            (
                Given {
                    detached: true,
                    ..release
                },
                "--record came with --volume or --detached",
                "a release of a detached volume compares the volume alone and no ENI: it is another \
                 release and needs an approval of its own; stop here and escalate",
            ),
            (
                Given {
                    volume: true,
                    manifest: true,
                    record: true,
                    ..Given::default()
                },
                "--record came with no --release",
                "give --release",
            ),
            (
                Given {
                    move_kept: true,
                    state_dir: true,
                    record: true,
                    ..Given::default()
                },
                "--move-kept came with --record, which a bind or a release takes",
                "give --release in the place of --move-kept",
            ),
            (
                Given {
                    earlier_boot: true,
                    ..release
                },
                "--release came with --earlier-boot, an option of a bind",
                "drop --earlier-boot from the release",
            ),
        ];
        for (given, cause, remedy) in slips {
            let slip = choose_one(&given).expect("the request chooses no one action");
            assert_eq!((slip.cause.as_str(), slip.remedy.as_str()), (cause, remedy));
        }
    }

    #[test]
    fn a_record_of_another_format_names_its_format_this_build_s_and_the_answer_of_a_build_that_writes_it()
     {
        let made = |path: &Path| {
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(path)
                .expect("premise: a fresh directory of this case");
        };
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("kestrike-bind-other-format-{}", std::process::id()));
        made(&dir);
        let recorded = |name: &str, bytes: &str| {
            let state = dir.join(name);
            made(&state);
            std::fs::write(state.join("mappings"), bytes).unwrap();
            state.to_str().unwrap().to_owned()
        };
        let other = |record| BindError::Mappings(MappingsError::OtherVersion { record, build: 5 });
        let version = || BindError::Mappings(MappingsError::Version);
        let lines = |error: &BindError, arguments: &Arguments| {
            let lines = bind_lines(error, arguments, None);
            assert_eq!(lines.len(), 3, "{lines:#?}");
            (lines[1].clone(), lines[2].clone())
        };
        let release = |error: &BindError, state: &str| {
            lines(error, &request(&["--release", "--state-dir", state]))
        };
        let mut seen = Vec::new();
        for (name, bytes, named, stated) in [
            // The refusal is of format 3, and the file states format 6 by the time the cause is
            // written: the clause reports that later read, made with no lock held, and says so.
            ("later", "format=6\ninstance=i-0\n", Some(3), Some(6)),
            ("below", "format=3\ninstance=i-0\n", Some(3), Some(3)),
            ("above", "format=6\ninstance=i-0\n", Some(6), Some(6)),
            ("unstated", "instance=i-0\n", None, None),
            ("zero", "format=0\ninstance=i-0\n", None, None),
            ("second-line", "boot=b\nformat=3\n", Some(3), None),
            ("leading-zero", "format=03\ninstance=i-0\n", None, None),
            ("past-u32", "format=4294967296\ninstance=i-0\n", None, None),
            ("no-line-feed", "format=3", Some(3), None),
        ] {
            let state = recorded(name, bytes);
            let error = named.map_or_else(version, other);
            seen.push((
                name,
                (named, stated),
                state.clone(),
                release(&error, &state),
            ));
        }
        let own = recorded("own", "format=4\ninstance=i-0\n");
        let (sixth, third, again) = (
            recorded("sixth", "format=6\n"),
            recorded("third", "format=3\n"),
            recorded("again", "format=3\n"),
        );
        let fifth = recorded("fifth", "format=5\n");
        let several = lines(
            &other(6),
            &request(&[
                "--release",
                "--state-dir",
                &own,
                "--other-state-dir",
                &fifth,
                "--other-state-dir",
                &sixth,
                "--other-state-dir",
                &third,
                "--other-state-dir",
                &again,
                "--other-state-dir",
                &third,
            ]),
        );
        let bound = bind_lines(
            &other(3),
            &bind_request(&["--other-state-dir", &third]),
            None,
        );
        std::fs::remove_dir_all(&dir).unwrap();
        let answer = |formats: &[u32]| {
            let builds: Vec<String> = (formats.iter())
                .map(|format| {
                    format!(
                        "a kestrike-bind that writes format {format} and answers --version prints family=Mappings with writes={format}-{format}"
                    )
                })
                .collect();
            format!(
                "; {}; a build from before that answer refuses --version with a usage line and exit status 2, and the binding's owner names the build that wrote a record",
                builds.join("; ")
            )
        };
        for (name, (named, stated), state, (cause, remedy)) in seen {
            let record = format!("{state}/mappings");
            let holds = match named {
                Some(format) => format!(
                    "holds mappings format {format} in its format= line, and this build reads formats 4 to 5 and writes format 5"
                ),
                None => "holds no format= line of a format this build reads".to_owned(),
            };
            let present = format!("kestrike-bind: cause: the record {record} {holds}");
            match stated {
                Some(format) => {
                    assert_eq!(
                        cause,
                        format!(
                            "{present}: the first line of {record} states format {format} at a later read with no lock held, and this build writes format 5"
                        ),
                        "{name}"
                    );
                    assert!(remedy.ends_with(&answer(&[format])), "{name}: {remedy}");
                }
                None => {
                    assert_eq!(cause, present, "{name}");
                    assert!(!remedy.contains("--version"), "{name}: {remedy}");
                }
            }
        }
        assert!(
            several.0.ends_with(&format!(
                ": the first line of {sixth}/mappings states format 6 at a later read with no lock held, the first line of {third}/mappings states format 3 at a later read with no lock held, the first line of {again}/mappings states format 3 at a later read with no lock held, and this build writes format 5"
            )),
            "each other record once, in the command's order, and no clause for the own record of this build's format: {several:#?}"
        );
        assert!(
            several.1.ends_with(&answer(&[3, 6])),
            "each format once, in ascending order: {several:#?}"
        );
        assert!(
            !several.0.contains(&format!("{fifth}/mappings")),
            "no clause for a record of format 5, which this build reads: {several:#?}"
        );
        assert!(
            bound[1].ends_with(&format!(
                ": the first line of {third}/mappings states format 3 at a later read with no lock held, and this build writes format 5"
            )),
            "{bound:#?}"
        );
        assert!(bound[2].ends_with(&answer(&[3])), "{bound:#?}");
        let own = version::text("kestrike-bind", None, &FORMATS);
        assert!(
            own.lines()
                .any(|line| line.starts_with("family=Mappings ") && line.ends_with(" writes=5-5")),
            "this build's own answer names the format the cause states: {own}"
        );
    }

    #[test]
    fn an_identity_refusal_names_the_volume_kind_or_serial_to_correct() {
        let bind = bind_request(&[]);
        let stated = bind_request(&["--kind", "nvme", "--serial", "AWS1"]);
        let others = bind_request(&["--other-state-dir", "/run/b", "--other-state-dir", "/run/c"]);
        type Case<'a> = (
            IdentityError,
            &'a Arguments,
            &'a str,
            &'a [&'a str],
            &'a [&'a str],
        );
        let nvme = "no controller on the kernel's nvme driver, which /sys/class/nvme lists, carries the serial";
        let release = "that bind stands, and kestrike-bind --release --state-dir <that directory>, with \
                       --other-state-dir for each other owner's state directory, once its owner \
                       confirms the binding and its dataplane has stopped, and with the record \
                       unchanged and every other bind, release and client start kept off that \
                       directory from the confirmation until the release takes its lock, returns \
                       the controller to nvme; where the confirmation or that hold cannot be \
                       kept, release nothing and escalate with this output to the owner of the \
                       host's bindings";
        let cases: [Case<'_>; 8] = [
            (
                IdentityError::NotFound,
                &bind,
                "kestrike-bind: identity: not-found",
                &[
                    nvme,
                    "carries the serial vol0123456789abcdef0, the vol form of --volume vol-0123456789abcdef0; a controller on vfio-pci or on no driver has no entry in that listing",
                ],
                &["give the --volume", release],
            ),
            (
                IdentityError::NotFound,
                &stated,
                "kestrike-bind: identity: not-found",
                &[nvme, "carries the serial AWS1, the --serial"],
                &["--serial", release],
            ),
            (
                IdentityError::NotFound,
                &others,
                "kestrike-bind: identity: not-found",
                &[nvme],
                &[
                    "give the --volume",
                    "--release --state-dir",
                    "look in the directories this command gave as --other-state-dir: /run/b, /run/c",
                ],
            ),
            (
                IdentityError::Duplicate,
                &stated,
                "kestrike-bind: identity: duplicate",
                &["more than one NVMe controller", "AWS1"],
                &[
                    "find why more than one controller reports that serial, or escalate with this \
                   output to the owner of the host's bindings",
                ],
            ),
            (
                IdentityError::KindModel {
                    kind: DeviceKind::Nvme,
                    read: Some("Amazon Elastic Block Store".into()),
                },
                &stated,
                "kestrike-bind: identity: kind-model kind=nvme model=\"Amazon Elastic Block Store\"",
                &["model \"Amazon Elastic Block Store\" is no model of --kind nvme"],
                &[
                    "give the --kind whose rows name that model",
                    "ebs \"Amazon Elastic Block Store\"",
                    "nvme \"Amazon EC2 NVMe Instance Storage\"",
                    "or the --serial of the controller meant",
                ],
            ),
            (
                IdentityError::KindPci {
                    kind: DeviceKind::Hdd,
                    read: Some((0x1d0f, 0xcd01)),
                },
                &stated,
                "kestrike-bind: identity: kind-pci kind=hdd pci=1d0f:cd01",
                &["PCI pair 1d0f:cd01 is no pair of --kind hdd"],
                &[
                    "give the --kind whose rows name that pair",
                    "ebs 1d0f:8061, nvme 1d0f:cd01, hdd 1d0f:8061, hdd 1d0f:cd02",
                ],
            ),
            (
                IdentityError::SerialStated {
                    kind: DeviceKind::Ebs,
                },
                &stated,
                "kestrike-bind: identity: serial-stated kind=ebs",
                &["gives --serial", "--kind ebs", "volume ID"],
                &[
                    "where --volume names the volume meant, drop --serial",
                    "with the serial that disk reports",
                ],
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
        // Resolution answers `kind-pci` only for a controller whose model a row of the kind names. Where no row of
        // any kind names the pair it read, no other `--kind` is the remedy: the remedy names the rows of the
        // stated kind alone, both of them under `hdd`, orders the escalation, and keeps the selector of the
        // controller meant for a command that named another: `--volume`, or `--serial` where one is stated.
        let unlisted = |kind, device, arguments: &Arguments| {
            let error = IdentityError::KindPci {
                kind,
                read: Some((0x1d0f, device)),
            };
            bind_lines(&BindError::Identity(error), arguments, None)
        };
        assert_eq!(
            unlisted(DeviceKind::Ebs, 0x0065, &bind),
            [
                "kestrike-bind: identity: kind-pci kind=ebs pci=1d0f:0065",
                "kestrike-bind: cause: the controller's PCI pair 1d0f:0065 is no pair of --kind ebs",
                "kestrike-bind: remedy: stop, and escalate with this output to the owner of the host's \
                 bindings: the controller's model is a model of --kind ebs, and under --kind ebs this \
                 build binds a controller of such a model on the PCI pair its row names alone, of \
                 these: ebs \"Amazon Elastic Block Store\" 1d0f:8061; no row of any kind names the pair \
                 read, and no option changes that; where the --volume names another controller than \
                 the one meant, give the --volume of the controller meant",
            ]
        );
        assert_eq!(
            unlisted(DeviceKind::Hdd, 0x0061, &stated),
            [
                "kestrike-bind: identity: kind-pci kind=hdd pci=1d0f:0061",
                "kestrike-bind: cause: the controller's PCI pair 1d0f:0061 is no pair of --kind hdd",
                "kestrike-bind: remedy: stop, and escalate with this output to the owner of the host's \
                 bindings: the controller's model is a model of --kind hdd, and under --kind hdd this \
                 build binds a controller of such a model on the PCI pair its row names alone, of \
                 these: hdd \"Amazon Elastic Block Store\" 1d0f:8061, hdd \"Amazon EC2 NVMe Instance \
                 Storage\" 1d0f:cd02; no row of any kind names the pair read, and no option changes \
                 that; where the --serial names another controller than the one meant, give the \
                 --serial of the controller meant",
            ]
        );
        // Resolution answers `kind-model` where no row of the stated kind names the model it read. Where no row of
        // any kind names that model, no `--kind` is the remedy either: the remedy orders the escalation, lists each
        // row's model, and keeps the selector of the controller meant, `--volume`, or `--serial` where one is
        // stated. A model that a row of another kind names keeps the remedy that gives the `--kind` whose rows
        // name it.
        let modelled = |kind, model: &str, arguments: &Arguments| {
            let error = IdentityError::KindModel {
                kind,
                read: Some(model.to_owned()),
            };
            bind_lines(&BindError::Identity(error), arguments, None)
        };
        assert_eq!(
            modelled(DeviceKind::Ebs, "Another model", &bind),
            [
                "kestrike-bind: identity: kind-model kind=ebs model=\"Another model\"",
                "kestrike-bind: cause: the controller's model \"Another model\" is no model of --kind ebs",
                "kestrike-bind: remedy: stop, and escalate with this output to the owner of the host's \
                 bindings: this build binds a controller of a model its rows name alone, of these: ebs \
                 \"Amazon Elastic Block Store\", nvme \"Amazon EC2 NVMe Instance Storage\", hdd \"Amazon \
                 Elastic Block Store\", hdd \"Amazon EC2 NVMe Instance Storage\"; no row of any kind names \
                 the model read, and no option changes that; where the --volume names another controller \
                 than the one meant, give the --volume of the controller meant",
            ]
        );
        assert_eq!(
            modelled(DeviceKind::Nvme, "Another model", &stated),
            [
                "kestrike-bind: identity: kind-model kind=nvme model=\"Another model\"",
                "kestrike-bind: cause: the controller's model \"Another model\" is no model of --kind nvme",
                "kestrike-bind: remedy: stop, and escalate with this output to the owner of the host's \
                 bindings: this build binds a controller of a model its rows name alone, of these: ebs \
                 \"Amazon Elastic Block Store\", nvme \"Amazon EC2 NVMe Instance Storage\", hdd \"Amazon \
                 Elastic Block Store\", hdd \"Amazon EC2 NVMe Instance Storage\"; no row of any kind names \
                 the model read, and no option changes that; where the --serial names another controller \
                 than the one meant, give the --serial of the controller meant",
            ]
        );
        assert_eq!(
            modelled(DeviceKind::Ebs, "Amazon EC2 NVMe Instance Storage", &bind),
            [
                "kestrike-bind: identity: kind-model kind=ebs model=\"Amazon EC2 NVMe Instance Storage\"",
                "kestrike-bind: cause: the controller's model \"Amazon EC2 NVMe Instance Storage\" is no model \
                 of --kind ebs",
                "kestrike-bind: remedy: give the --kind whose rows name that model, of these: ebs \"Amazon \
                 Elastic Block Store\", nvme \"Amazon EC2 NVMe Instance Storage\", hdd \"Amazon Elastic Block \
                 Store\", hdd \"Amazon EC2 NVMe Instance Storage\"; or the --volume of the controller meant",
            ]
        );
    }

    fn eni_request() -> Arguments {
        request(&[
            "--wc-manifest",
            MANIFEST,
            "--eni",
            "eni-0123456789abcdef0",
            "--peer",
            "10.0.0.2",
        ])
    }

    fn class(listed: &[&str], whole: bool) -> EniClass {
        EniClass {
            listed: listed.iter().map(|entry| (*entry).to_owned()).collect(),
            whole,
        }
    }

    #[test]
    fn a_refusal_of_a_configured_interface_lists_each_class_as_the_run_read_it() {
        let eni = eni_request();
        let default = "default via 10.0.1.1 proto dhcp src 10.0.1.5 metric 513";
        let policy = [
            "default via 10.0.1.1 table 10001 proto dhcp src 10.0.1.5 metric 513",
            "10.0.1.0/24 table 10001 proto dhcp scope link src 10.0.1.5 metric 513",
        ];
        let rule = "32765: from 10.0.1.5 lookup 10001";
        let every = EniClasses {
            defaults: class(&[default], true),
            tables: class(&policy, true),
            rules: class(&[rule], true),
        };
        let read = format!(
            "of that interface the ip listings of this run read main-table default routes: \
             {default}; routes of other tables: {}, {}; rules that name it: {rule}",
            policy[0], policy[1]
        );
        let codes: [(EniError, &str, &str); 3] = [
            (
                EniError::Management,
                "kestrike-bind: Eni(Management)",
                "a main-table IPv4 route to the destination 0.0.0.0, as a default route is, or \
                 an IPv6 default route on the interface of --eni eni-0123456789abcdef0",
            ),
            (
                EniError::Unverifiable("routes"),
                "kestrike-bind: Eni(Unverifiable(\"routes\"))",
                "a route of the interface of --eni eni-0123456789abcdef0 lies outside what a \
                 release restores, a route of the host stands beside one of its routes or could \
                 leave with the interface or its addresses, the IPv4 listing of every table \
                 holds a route under the interface's name that the IPv4 listing by device does \
                 not, the kernel's own listing of its IPv6 routes, /proc/net/ipv6_route, holds a \
                 line on the interface that the IPv6 ip listing does not account for, or a route \
                 of a listing could not be read",
            ),
            (
                EniError::Unverifiable("rules"),
                "kestrike-bind: Eni(Unverifiable(\"rules\"))",
                "a word behind the priority of an IPv4 rule that the capture read is the name of \
                 the interface of --eni eni-0123456789abcdef0, a word of one of its altnames or \
                 one of its addresses, as a table's or a protocol's name can be, or the iif or \
                 oif of a rule of either family is, whole, that name or one of its altnames, or \
                 the src or dst of an IPv6 rule is the interface's link-local address, or the \
                 iif or oif of a rule of either family stands without the kernel's mark of a \
                 detached name and no link of the link listing of that rule's own ip process \
                 holds that name, as a rule made by an alternative name that was then taken off \
                 its device does until the rule is removed or a device holds the name again, or \
                 a rule of a JSON rule listing stands outside the form the tool takes; of that \
                 interface",
            ),
        ];
        let empty = EniClasses {
            defaults: class(&[], true),
            tables: class(&[], true),
            rules: class(&[], true),
        };
        let unread = EniClasses {
            rules: class(&[], false),
            ..empty.clone()
        };
        for (error, first, condition) in codes {
            let error = BindError::Eni(error);
            let lines = eni_lines(&error, &eni, None, &every);
            assert_slip(
                &lines,
                first,
                &[condition, &read],
                &[
                    "escalate with this output to the owner of the host's bindings",
                    "only while none of the three classes holds an entry",
                    "amazon-ec2-net-utils does on Amazon Linux 2023",
                    "writes them again when the interface returns to ena at a release, until the \
                     deployment takes the interface out of that service (RB-bind-volume, for a \
                     bind of an ebs volume)",
                ],
            );
            let short = eni_lines(&error, &eni, None, &unread);
            assert!(short[2].contains("network service"), "{short:#?}");
            let none = eni_lines(&error, &eni, None, &empty);
            assert_slip(
                &none,
                first,
                &[
                    "main-table default routes: none; routes of other tables: none; rules that name it: none",
                ],
                &[
                    "escalate with this output to the owner of the host's bindings",
                    "the ip listings of this run held no entry of the three classes",
                ],
            );
            assert!(!none[2].contains("network service"), "{none:#?}");
            for word in ["remove", "delete", "flush", " del "] {
                for lines in [&lines, &short, &none] {
                    assert!(!lines[2].contains(word), "{word}: {lines:#?}");
                }
            }
        }
        let many: Vec<String> = (0..10).map(|n| format!("10.{n}.0.0/16 table 7")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let rows: [(EniClasses, &str); 3] = [
            (
                EniClasses::default(),
                "main-table default routes: unread; routes of other tables: unread; rules that \
                 name it: unread",
            ),
            (
                EniClasses {
                    defaults: class(&[], true),
                    tables: class(&[policy[0]], false),
                    rules: class(&[], true),
                },
                "main-table default routes: none; routes of other tables: default via 10.0.1.1 \
                 table 10001 proto dhcp src 10.0.1.5 metric 513, and the rest unread; rules \
                 that name it: none",
            ),
            (
                EniClasses {
                    defaults: class(&[default], true),
                    tables: class(&many, true),
                    rules: class(&[], false),
                },
                "routes of other tables: 10.0.0.0/16 table 7, 10.1.0.0/16 table 7, 10.2.0.0/16 \
                 table 7, 10.3.0.0/16 table 7, 10.4.0.0/16 table 7, 10.5.0.0/16 table 7, \
                 10.6.0.0/16 table 7, 10.7.0.0/16 table 7, and 2 more; rules that name it: \
                 unread",
            ),
        ];
        for (classes, read) in rows {
            let management = BindError::Eni(EniError::Management);
            let lines = eni_lines(&management, &eni, None, &classes);
            assert_slip(&lines, "kestrike-bind: Eni(Management)", &[read], &[]);
        }
        let (help, _) = help_and_step_3();
        for (read, word) in [(class(&[], true), "none"), (class(&[], false), "unread")] {
            assert_eq!(class_text("a class", &read), format!("a class: {word}"));
            assert!(help.contains(&format!("`{word}`")), "the help names {word}");
        }
        let bound = [
            "one", "two", "three", "four", "five", "six", "seven", "eight",
        ];
        let stated = format!("at most {} with the count of the rest", bound[LISTED - 1]);
        assert!(
            help.contains(&stated),
            "the help states the bound: {stated}"
        );
        let partial = class_text("a class", &class(&many[..1], false));
        let suffix = partial.rsplit(", ").next().unwrap_or_default();
        assert!(
            help.contains(&format!("`{suffix}`")),
            "the help names {suffix}"
        );
        let eight = many[..8].join(", ");
        for (entries, whole, text) in [
            (8, true, eight.clone()),
            (9, true, format!("{eight}, and 1 more")),
            (
                9,
                false,
                format!("{eight}, and 1 more, and the rest unread"),
            ),
        ] {
            let read = class(&many[..entries], whole);
            assert_eq!(class_text("a class", &read), format!("a class: {text}"));
        }
    }

    #[test]
    fn a_refused_inotify_instance_names_the_cause_and_the_act_its_error_stands_for() {
        let lines = |errno| {
            let refused = BindError::Identity(IdentityError::InotifyInstance(Some(errno)));
            bind_lines(&refused, &bind_request(&[]), None)
        };
        let first = |errno| {
            let error = io::Error::from_raw_os_error(errno);
            format!(
                "kestrike-bind: identity: inotify-instance \
                 bound=fs.inotify.max_user_instances error={error}"
            )
        };
        let refused = "the kernel granted the check of the volume's use no inotify instance";
        let escalate = "escalate with this output to the owner of the host's bindings";
        assert_slip(
            &lines(libc::EMFILE),
            &first(libc::EMFILE),
            &[
                refused,
                "across all of that user's processes (fs.inotify.max_user_instances) and for \
                 this process's own descriptor limit, and does not tell the two apart",
            ],
            &[
                "run the bind again once instances of the user are free, stop no process for it",
                escalate,
                "/proc/sys/fs/inotify/max_user_instances reads the bound",
                "anon_inode:inotify",
            ],
        );
        for (errno, state) in [
            (libc::ENFILE, "the host's limit of open files is reached"),
            (libc::ENOMEM, "the kernel had no memory for one"),
            (libc::EPERM, refused),
        ] {
            let host = lines(errno);
            assert_slip(&host, &first(errno), &[refused, state], &[escalate]);
            for quota in [
                "max_user_instances",
                "instances of the user",
                "run the bind again",
            ] {
                assert!(
                    !host[1].contains(quota),
                    "errno {errno}: {quota}: {host:#?}"
                );
                assert!(
                    !host[2].contains(quota),
                    "errno {errno}: {quota}: {host:#?}"
                );
            }
        }
        let unverifiable = BindError::Identity(IdentityError::Unverifiable("configfs"));
        assert_eq!(
            bind_lines(&unverifiable, &bind_request(&[]), None),
            ["kestrike-bind: identity: unverifiable what=configfs"]
        );
    }

    #[test]
    fn a_refused_local_ipv4s_names_the_address_rule_the_listing_and_the_escalation() {
        let eni = eni_request();
        let refused = BindError::Eni(EniError::Attribute("local-ipv4s"));
        assert_slip(
            &bind_lines(&refused, &eni, None),
            "kestrike-bind: Eni(Attribute(\"local-ipv4s\"))",
            &[
                "local-ipv4s of --eni eni-0123456789abcdef0 is not one IPv4 address inside the \
                 interface's subnet, or the interface does not hold that address",
                "ip -4 addr show dev <device> lists the interface's addresses",
            ],
            &["escalate with this output to the owner of the host's bindings"],
        );
        let other = BindError::Eni(EniError::Attribute("mac"));
        assert_eq!(
            bind_lines(&other, &eni, None),
            ["kestrike-bind: Eni(Attribute(\"mac\"))"]
        );
    }

    #[test]
    fn each_unverifiable_word_of_an_eni_refusal_names_its_condition_and_the_escalation() {
        let (eni, release) = (eni_request(), release_request(&[]));
        let escalate = "kestrike-bind: remedy: escalate with this output to the owner of the \
                        host's bindings";
        let stated: [(&str, &str); 13] = [
            ("master", "a port of a bond, a bridge or a VRF"),
            ("upper", "stacked on the interface"),
            (
                "label",
                "a label other than the interface's name, as ens6:1 is",
            ),
            ("scope", "lists no scope or another scope than global"),
            ("peer", "names a peer"),
            (
                "broadcast",
                "is the broadcast address of another of its addresses",
            ),
            ("deprecated", "is deprecated"),
            (
                "ipv6",
                "an IPv6 address other than one link-local address, or an IPv6 address arrived on \
                 it between the tool's two reads of its addresses, where a second bind can pass",
            ),
            ("text", "opens with no index"),
            (
                "tables",
                "or that holds none while the kernel's own listing of its IPv6 routes holds a route, \
                 no route outside the main table",
            ),
            (
                "network",
                "its thread runs in its process's network namespace",
            ),
            (
                "name",
                "uevent counter could not be read as a number, or moved while the tool read",
            ),
            (
                "version",
                "the host's ip is no iproute2 6.2.0 or newer, or ip -V did not print its version \
                 in the one form the tool takes, or its run failed or wrote to its standard error",
            ),
        ];
        let unread =
            "the tool could not read the part of the interface's network state that the word";
        let changed = "changed during the read";
        let unshown = "; or, ahead of that read, the tool could not show, from the mount table and the \
                       namespace files of /proc, that its thread runs in its process's network namespace";
        let read = [
            ("flags", false, false),
            ("mtu", false, false),
            ("ip", true, false),
            ("addresses", true, true),
            ("route", true, true),
            ("ipv6_route", true, false),
            ("class/net", true, false),
            ("neighbors", true, true),
        ];
        let conditions = (stated
            .iter()
            .map(|(word, text)| (*word, (*text).to_owned(), None)))
        .chain(read.map(|(word, change, checked)| {
            let condition = format!("{unread} {word} names");
            (word, condition, Some((change, checked)))
        }));
        let mut held = std::collections::BTreeSet::from(["routes".to_owned(), "rules".to_owned()]);
        for (word, condition, change) in conditions {
            let error = BindError::Eni(EniError::Unverifiable(word));
            let first = format!("kestrike-bind: Eni(Unverifiable(\"{word}\"))");
            let lines = bind_lines(&error, &eni, None);
            assert_slip(&lines, &first, &[&condition], &[]);
            assert_eq!(lines[2], escalate, "{word}");
            let listing = match word {
                "label" | "scope" | "peer" | "deprecated" | "broadcast" => {
                    "; ip -4 addr show dev <device> shows it"
                }
                "ipv6" => "; ip -6 addr show dev <device> shows it",
                "master" => "; ip link show dev <device> shows it",
                "upper" => "; ls /sys/class/net/<device> shows it",
                _ => "",
            };
            assert!(lines[1].ends_with(listing), "{word}: {}", lines[1]);
            assert_eq!(
                lines[1].contains(" shows it"),
                !listing.is_empty(),
                "{word}"
            );
            assert_eq!(
                lines[1].contains(changed),
                change.is_some_and(|(change, _)| change),
                "{word}: {}",
                lines[1]
            );
            assert_eq!(lines[1].contains(unread), change.is_some(), "{word}");
            let checked = change.is_some_and(|(_, checked)| checked);
            assert_eq!(lines[1].ends_with(unshown), checked, "{word}: {}", lines[1]);
            let others = (stated.iter())
                .filter(|(other, _)| *other != word && !(checked && *other == "network"));
            for (other, text) in others {
                assert!(
                    !lines[1].contains(text),
                    "{word} prints the text of {other}"
                );
            }
            held.insert(word.to_owned());
        }
        let network = BindError::Eni(EniError::Unverifiable("network"));
        assert_slip(
            &bind_lines(&network, &release, None),
            "kestrike-bind: Eni(Unverifiable(\"network\"))",
            &[
                "could not show",
                "its thread runs in its process's network namespace",
            ],
            &[
                "escalate with this output",
                "leave the record /run/kb/mappings in place",
            ],
        );
        let unknown = BindError::Eni(EniError::Unverifiable("other"));
        assert_eq!(
            bind_lines(&unknown, &eni, None),
            ["kestrike-bind: Eni(Unverifiable(\"other\"))"]
        );
        // A bind's failed read of the tool's version prints the same first line, and the cause
        // of `version` with the read's own error behind it.
        let unread = BindError::IpVersion(io::Error::other("the run of ip -V failed"));
        let lines = bind_lines(&unread, &eni, None);
        assert_slip(
            &lines,
            "kestrike-bind: Eni(Unverifiable(\"version\"))",
            &[
                "its run failed or wrote to its standard error; the tool's read of ip -V ended \
                 with: the run of ip -V failed",
            ],
            &[],
        );
        assert_eq!(lines[2], escalate, "a failed read of the version");
        let mut words = std::collections::BTreeSet::new();
        let mut checks = std::collections::BTreeSet::new();
        for file in ["eni.rs", "binder.rs", "listing.rs"] {
            let path = format!("{}/src/bind/{file}", env!("CARGO_MANIFEST_DIR"));
            let source = std::fs::read_to_string(path).expect("premise: the bind module's source");
            for mark in [
                "EniError::Unverifiable(\"",
                "leader_network(\"",
                "Refusal::Address(\"",
            ] {
                for (at, _) in source.match_indices(mark) {
                    let word = &source[at + mark.len()..];
                    let word = word[..word.find('"').unwrap_or(0)].to_owned();
                    if mark.starts_with("leader_network") {
                        checks.insert(word.clone());
                    }
                    words.insert(word);
                }
            }
        }
        assert_eq!(
            words, held,
            "(the words the bind module's source refuses with, the words this case holds a text for)"
        );
        let checked: std::collections::BTreeSet<String> = (read.iter())
            .filter(|(_, _, checked)| *checked)
            .map(|(word, ..)| (*word).to_owned())
            .chain(["network".to_owned()])
            .collect();
        assert_eq!(
            checks, checked,
            "(the words the bind module's source gives at its check of the network namespace, the words whose \
             cause this case holds to that check)"
        );
    }

    #[test]
    fn an_eni_refusal_names_the_eni_or_peer_to_correct() {
        let eni = eni_request();
        let held = "give the --eni of an interface attached to this instance; or, where a bind under \
                    another state directory holds the interface, that bind stands, and \
                    kestrike-bind --release --state-dir <that directory>, with --other-state-dir \
                    for each other owner's state directory, once its owner confirms the binding \
                    and its dataplane has stopped, and with the record unchanged and every other \
                    bind, release and client start kept off that directory from the confirmation \
                    until the release takes its lock, returns the interface to ena; where the \
                    confirmation or that hold cannot be kept, release nothing and escalate with \
                    this output to the owner of the host's bindings";
        let cases: [(EniError, &str, &[&str], &[&str]); 3] = [
            (
                EniError::NotFound,
                "kestrike-bind: Eni(NotFound)",
                &["lists no interface eni-0123456789abcdef0"],
                &[held],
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
                &["the next hop 10.0.0.1 toward the --peer addresses 10.0.0.2 stayed unresolved"],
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
    fn a_refusal_for_another_owner_s_record_names_the_record_its_boot_and_what_opens_the_way() {
        let refused = |record| BindError::OtherOwner {
            bdf: "0000:00:1f.0".into(),
            state_dir: "/run/b".into(),
            record,
        };
        let first = "kestrike-bind: OtherOwner { bdf: \"0000:00:1f.0\", state_dir: \"/run/b\" }";
        let boot = || "6f2a9a1c-0000-4000-8000-000000000001".to_owned();
        let named = || OtherRecord::Named {
            boot: boot(),
            at: "0000:00:1d.0".to_owned(),
        };
        let other = "the record /run/b/mappings, of the state directory of another owner that \
                     this command names as --other-state-dir,";
        let kept = "keep every --other-state-dir of this command, and where that owner cannot \
                    be reached or its command refuses as well, escalate with this output to the \
                    owner of the host's bindings";
        let rules = "that owner's operator rules on that record, by a bind with --earlier-boot \
                     or a release in that directory";
        let bind = bind_request(&["--other-state-dir", "/run/b"]);
        assert_slip(
            &bind_lines(&refused(OtherRecord::Running), &bind, None),
            first,
            &[
                other,
                "is of the running boot of this instance and names the PCI address \
                 0000:00:1f.0, where a device of this command stands: a record of the running \
                 boot holds the device at its address, where its owner bound a device in this \
                 boot",
            ],
            &[
                "where the binding meant belongs to another directory, give that one as \
                 --state-dir, name this command's --state-dir with --other-state-dir and keep every \
                 --other-state-dir of this command; otherwise that owner's release, with the \
                 directories that its bind \
                 named and that stand on the host now, ends that binding and removes that record, \
                 and its operator rules on it; a release over a record of mappings format 5 passes",
                kept,
            ],
        );
        let moved = "where the binding meant belongs to another directory, give that one as \
                     --state-dir, name this command's --state-dir with --other-state-dir and keep \
                     every --other-state-dir of this command; where two state directories name one \
                     device, that owner's operator rules";
        assert_slip(
            &bind_lines(&refused(named()), &bind, None),
            first,
            &[
                other,
                "is of the earlier boot 6f2a9a1c-0000-4000-8000-000000000001 of this instance \
                 and names the serial of this command's controller, the device at 0000:00:1f.0, \
                 which that record names at 0000:00:1d.0: a record of an earlier boot",
            ],
            &[moved, rules, kept],
        );
        let eni = "eni-0123456789abcdef0";
        let eni = request(&[
            "--wc-manifest",
            MANIFEST,
            "--eni",
            eni,
            "--peer",
            "10.0.1.9",
        ]);
        let lines = bind_lines(&refused(named()), &eni, None);
        assert!(
            lines[1].contains("and names the ID of this command's ENI, the device at"),
            "{lines:#?}"
        );
        let release = release_request(&["--other-state-dir", "/run/b"]);
        let lines = bind_lines(&refused(OtherRecord::Running), &release, None);
        assert!(
            lines[1].contains(
                "and names the PCI address 0000:00:1f.0, which the record /run/kb/mappings of \
                 this release names as well: a record of the running boot"
            ),
            "{lines:#?}"
        );
        assert!(
            lines[2].contains(
                "ends that binding and removes that record, and its operator rules on it; where \
                 this release's own record is of an earlier boot it owes no restore, so leave it \
                 in place, stop no serving owner for it, and release it again behind that \
                 owner's next planned release; a release over a record of mappings format 5 passes"
            ),
            "{lines:#?}"
        );
        let controller = "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0";
        let advice = "address is empty, a release of a detached volume compares the volume alone and \
                      no ENI: it is another release and needs an approval of its own; stop here and \
                      escalate; keep every";
        for identity in [controller, WHOLE] {
            let named = release_request(&["--record", identity]);
            let named = bind_lines(&refused(OtherRecord::Unheld { boot: boot() }), &named, None);
            assert!(named[2].contains(advice), "{identity}: {named:#?}");
            assert!(!named[2].contains("--detached"), "{identity}: {named:#?}");
        }
        let lines = bind_lines(
            &refused(OtherRecord::Unheld { boot: boot() }),
            &release,
            None,
        );
        assert_slip(
            &lines,
            first,
            &[
                other,
                "is of the earlier boot 6f2a9a1c-0000-4000-8000-000000000001 of this instance \
                 and names the PCI address 0000:00:1f.0, which the record /run/kb/mappings of \
                 this release names for another device, and this release does not hold what \
                 stands there to its record: its own record is of mappings format 4 and states \
                 no mark of the device, and the address is empty, or its function carries no \
                 vfio-pci override and is on no driver, on a driver that is neither vfio-pci \
                 nor the kernel driver of its kind, or a controller on nvme that the host does \
                 not show under the recorded volume's serial",
            ],
            &[
                "restore nothing by hand; where that record's volume or ENI stands at another \
                 address, that owner's bind with --earlier-boot replaces that record, behind \
                 which this check passes; where this release's volume was detached and the \
                 controller's address is empty, run this release with --volume and --detached",
                kept,
                "who rules on a reboot of the instance",
            ],
        );
        assert!(
            !lines[2].contains("a release in that directory"),
            "the remedy names no release in the other owner's directory: {lines:#?}"
        );
        assert_slip(
            &bind_lines(&refused(OtherRecord::Other), &bind, None),
            first,
            &[
                other,
                "names the PCI address 0000:00:1f.0 of a device of this command, and it is \
                 neither of the running boot nor of an earlier boot of this instance",
            ],
            &["a release in that directory refuses such a record, so escalate"],
        );
    }

    #[test]
    fn a_refusal_of_the_host_s_state_prints_its_first_line_alone() {
        let bind = bind_request(&[]);
        let state = DeviceState {
            bdf: "0000:00:1f.0".into(),
            driver: None,
            driver_override: None,
        };
        let state_line =
            "DeviceState { bdf: \"0000:00:1f.0\", driver: None, driver_override: None }";
        let alone: [(BindError, String); 27] = [
            (
                BindError::NotRecorded(state.clone()),
                format!("kestrike-bind: NotRecorded({state_line})"),
            ),
            (
                BindError::Network(state.clone()),
                format!("kestrike-bind: Network({state_line})"),
            ),
            (
                BindError::Unrestored(Box::new((BindError::Changed, BindError::Host))),
                "kestrike-bind: Unrestored((Changed, Host))".into(),
            ),
            (
                BindError::VfioGroup("node"),
                "kestrike-bind: VfioGroup(\"node\")".into(),
            ),
            (
                BindError::Step {
                    step: "bind",
                    error: None,
                    state: state.clone(),
                },
                format!("kestrike-bind: bind did not take effect; device now {state_line}"),
            ),
            (BindError::Request, "kestrike-bind: Request".into()),
            (
                BindError::Wc(WcError::Mapping),
                "kestrike-bind: Wc(Mapping)".into(),
            ),
            (
                BindError::Wc(WcError::Unverifiable),
                "kestrike-bind: Wc(Unverifiable)".into(),
            ),
            (
                BindError::Mappings(MappingsError::Format("format")),
                "kestrike-bind: Mappings(Format(\"format\"))".into(),
            ),
            (
                BindError::Mappings(MappingsError::Instance),
                "kestrike-bind: Mappings(Instance)".into(),
            ),
            (
                BindError::Mappings(MappingsError::Version),
                "kestrike-bind: Mappings(Version)".into(),
            ),
            (
                BindError::Identity(IdentityError::KindPci {
                    kind: DeviceKind::Nvme,
                    read: None,
                }),
                "kestrike-bind: identity: kind-pci kind=nvme pci=unreadable".into(),
            ),
            (
                BindError::Identity(IdentityError::Unverifiable("processes")),
                "kestrike-bind: identity: unverifiable what=processes".into(),
            ),
            (
                BindError::Identity(IdentityError::Namespaces(2)),
                "kestrike-bind: identity: namespaces count=2".into(),
            ),
            (
                BindError::Eni(EniError::Duplicate),
                "kestrike-bind: Eni(Duplicate)".into(),
            ),
            (
                BindError::Eni(EniError::Neighbor(Ipv4Addr::new(10, 0, 0, 1))),
                "kestrike-bind: Eni(Neighbor(10.0.0.1))".into(),
            ),
            (
                BindError::Eni(EniError::Limit("deadline")),
                "kestrike-bind: Eni(Limit(\"deadline\"))".into(),
            ),
            (
                BindError::Eni(EniError::NotEna),
                "kestrike-bind: Eni(NotEna)".into(),
            ),
            (BindError::Changed, "kestrike-bind: Changed".into()),
            (BindError::Group, "kestrike-bind: Group".into()),
            (BindError::Host, "kestrike-bind: Host".into()),
            (BindError::VfioInUse, "kestrike-bind: VfioInUse".into()),
            (
                BindError::Lock(io::ErrorKind::PermissionDenied.into()),
                "kestrike-bind: Lock(Kind(PermissionDenied)): permission denied".into(),
            ),
            // The refusal of a lock file's owner, as `docs/runbooks/failover/RB-bind-volume.md` quotes its line: the
            // refusal's name, the file's user and the directory's, two IDs that differ.
            (
                BindError::Lock(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    LockOwnerRefusal {
                        owner: 1001,
                        directory: 1002,
                    },
                )),
                "kestrike-bind: Lock(Custom { kind: PermissionDenied, error: LockOwnerRefusal { owner: 1001, directory: 1002 } }): the lock file bind.lock is owned by user 1001, not by user 1002, the owner of its directory".into(),
            ),
            (
                BindError::RecordChanged {
                    state_dir: "/run/b".into(),
                },
                "kestrike-bind: RecordChanged { state_dir: \"/run/b\" }".into(),
            ),
            (
                BindError::Identity(IdentityError::InUse("nvme1n1".into())),
                "kestrike-bind: identity: in-use device=nvme1n1".into(),
            ),
            (
                BindError::Mappings(MappingsError::Boot),
                "kestrike-bind: Mappings(Boot)".into(),
            ),
        ];
        for (error, first) in alone {
            assert_eq!(bind_lines(&error, &bind, None), [first]);
        }
    }

    #[test]
    fn a_held_lock_names_the_lock_file_its_holders_and_an_act_for_its_action() {
        let held = || BindError::Lock(io::ErrorKind::WouldBlock.into());
        let first = "kestrike-bind: Lock(Kind(WouldBlock)): operation would block";
        let cause: [&str; 3] = [
            "the lock file /run/kb/bind.lock of the state directory",
            "a bind or a release of that directory, a kestrike-client started with its mappings \
             file and a kestrike-soak run each keep until their process exits",
            "the lock of one of this command's devices under /run/kestrike-bind",
        ];
        let kept = "leave /run/kb/bind.lock in place: behind a removed lock file the next command \
                    locks a new file while the holder keeps the old one";
        let escalate = "escalate with this output to the owner of the host's bindings";
        let bound = bind_lines(&held(), &bind_request(&[]), None);
        let again = "run the bind again only once a holder that is a bind or a release of this \
                     directory has ended";
        assert_slip(&bound, first, &cause, &[kept, again, escalate]);
        let earlier = bind_lines(&held(), &bind_request(&["--earlier-boot"]), None);
        assert_slip(&earlier, first, &cause, &[kept, again, escalate]);
        let released = bind_lines(&held(), &release_request(&[]), None);
        let record = "leave the record /run/kb/mappings in place";
        assert_slip(&released, first, &cause, &[kept, escalate, record]);
        for retry in [
            "run the command again",
            "run the bind again",
            "run the release again",
        ] {
            assert!(!released[2].contains(retry), "{retry}: {released:#?}");
        }
        // The lock file's path names the state directory, so its lines print the directory's
        // bytes outside printable ASCII escaped, as the record's path beside it.
        let spaced = bind_lines(&held(), &asked_at(Path::new("/run/kb \u{a0}"), true), None);
        assert_slip(
            &spaced,
            first,
            &["the lock file /run/kb \\xc2\\xa0/bind.lock of the state directory"],
            &[
                "leave /run/kb \\xc2\\xa0/bind.lock in place",
                "leave the record /run/kb \\xc2\\xa0/mappings in place",
            ],
        );
        let raw = BindError::Lock(io::Error::from_raw_os_error(libc::EWOULDBLOCK));
        for request in [bind_request(&[]), release_request(&[])] {
            let lines = bind_lines(&raw, &request, None);
            assert_eq!(
                lines.len(),
                1,
                "a call's own EWOULDBLOCK names no holder: {lines:#?}"
            );
        }
    }

    #[test]
    fn a_marked_directory_names_the_ended_owner_the_reboot_and_the_bind_behind_it() {
        let held = "holds this boot's id: a process may have taken this state directory's device in \
                    this boot, and no stop of it was proven; reboot the host before the next start";
        let cause = [
            "the owner of the state directory \"/run/kb\" ended in this boot with no stop of its \
             devices proven, as a killed owner does",
            "its devices can still write its memory",
            "took no device lock, read no record and wrote no driver file, no network state and \
             no record",
        ];
        let remedy = ["reboot the host, then bind with --earlier-boot"];
        let aside = || {
            let current = Box::new(BootMarkRefusal::Current);
            BootMarkRefusal::Aside("cell-unstopped.7.aside".into(), current)
        };
        for request in [
            bind_request(&[]),
            bind_request(&["--earlier-boot"]),
            release_request(&[]),
        ] {
            let marked = BindError::Marked(BootMarkRefusal::Current);
            let first = format!("kestrike-bind: Marked: cell-unstopped {held}");
            assert_slip(
                &bind_lines(&marked, &request, None),
                &first,
                &cause,
                &remedy,
            );
            let first = format!("kestrike-bind: Marked: cell-unstopped.7.aside {held}");
            let set_aside = BindError::Marked(aside());
            assert_slip(
                &bind_lines(&set_aside, &request, None),
                &first,
                &cause,
                &remedy,
            );
        }
        let above = |refusal| {
            let above = BootMarkRefusal::Above("/run/drive".into(), Box::new(refusal));
            bind_lines(&BindError::Marked(above), &bind_request(&[]), None)
        };
        for (lines, entry, place) in [
            (
                above(BootMarkRefusal::Current),
                "cell-unstopped holds this boot's id",
                "the owner of the state directory \"/run/drive\" ended in this boot",
            ),
            (
                above(aside()),
                "cell-unstopped.7.aside holds this boot's id",
                "the owner of the state directory \"/run/drive\" ended in this boot",
            ),
            (
                above(BootMarkRefusal::Malformed),
                "cell-unstopped holds no boot's id",
                "an entry of the state directory \"/run/drive\" at the name of the mark",
            ),
        ] {
            assert!(
                lines[0].starts_with(&format!("kestrike-bind: Marked: {entry}")),
                "{lines:#?}"
            );
            assert!(
                lines[1].contains(place),
                "the directory in which the mark stands: {lines:#?}"
            );
        }
        let malformed = BindError::Marked(BootMarkRefusal::Malformed);
        let lines = bind_lines(&malformed, &release_request(&[]), None);
        let first = "kestrike-bind: Marked: cell-unstopped holds no boot's id; reboot the host before \
                     the next start and remove the file";
        let unread = ["does not read as the mark of another boot", cause[2]];
        let asked = [
            "remove the entry behind the reboot where the line asks for that",
            "then bind with --earlier-boot",
        ];
        assert_slip(&lines, first, &unread, &asked);
        assert!(!lines[1].contains("ended in this boot"), "{lines:#?}");
    }

    #[test]
    fn an_exchanged_function_names_the_bind_s_second_check_and_its_move() {
        let bdf = "0000:00:1f.0";
        let exchanged = BindError::Exchanged { bdf: bdf.into() };
        let first = format!("kestrike-bind: Exchanged {{ bdf: {bdf:?} }}");
        let cause = [
            "/sys/bus/pci/devices/0000:00:1f.0 showed another inode number than the mark the bind \
             recorded for that address, or none",
            "behind the bind's second check of that device, with no driver file of it written, or \
             behind the bind's move",
            "the bind could not confirm that the function it checked still stands at this address",
            "the bind restored each device it moved",
        ];
        let remedy = ["run the bind again once the volume's or the ENI's attachment stands"];
        for request in [bind_request(&[]), bind_request(&["--earlier-boot"])] {
            let lines = bind_lines(&exchanged, &request, None);
            assert_slip(&lines, &first, &cause, &remedy);
            assert!(!lines[1].contains("left the address"), "{lines:#?}");
        }
    }

    #[test]
    fn the_bind_of_one_owner_of_a_shared_drive_and_no_other_bind_takes_the_owners_file() {
        let file = Path::new("/etc/kestrike/owner.conf");
        assert_eq!(paired(None::<u8>, None), Ok(None));
        assert_eq!(paired(Some(1), Some(file)), Ok(Some((1, file))));
        let missing = paired(Some(1), None).unwrap_err();
        assert!(missing.contains("takes --owner-file <file>"), "{missing}");
        let elsewhere = paired(None::<u8>, Some(file)).unwrap_err();
        assert!(
            elsewhere.starts_with("--owner-file goes with"),
            "{elsewhere}"
        );
        let eni = [
            "--wc-manifest",
            MANIFEST,
            "--eni",
            UNIT_ENI,
            "--peer",
            "10.0.1.9",
        ];
        assert_eq!(request(&eni).owner_file, None);
        let given = request(&[&eni[..], &["--owner-file", "/etc/kestrike/owner.conf"]].concat());
        assert_eq!(given.owner_file.as_deref(), Some(file));
    }

    #[test]
    fn a_broken_rule_of_a_shared_drive_s_root_names_the_directory_and_the_bind_that_keeps_the_rule()
    {
        let root = |state_dir: &str, rule| BindError::Root {
            state_dir: state_dir.into(),
            rule,
        };
        let kept = "this command took no device lock and wrote no driver file and no record";
        let bind = bind_request(&[]);
        assert_slip(
            &bind_lines(&root("/run/kb", RootRule::DriveAlone), &bind, None),
            "kestrike-bind: Root(DriveAlone) { state_dir: \"/run/kb\" }",
            &["that record names the controller alone", kept],
            &[
                "bind the drive with --volume and no --eni in /run/kb, and each owner's interface \
                 with --eni and no --volume in /run/kb/owner.<k>",
            ],
        );
        assert_slip(
            &bind_lines(
                &root("/run/kb/owner.1", RootRule::FunctionAlone),
                &bind,
                None,
            ),
            "kestrike-bind: Root(FunctionAlone) { state_dir: \"/run/kb/owner.1\" }",
            &["an owner's record names one network interface alone", kept],
            &["give /run/kb/owner.1 one --eni with its --peer addresses and no --volume"],
        );
        assert_slip(
            &bind_lines(&root("/run/kb", RootRule::Inside), &bind, None),
            "kestrike-bind: Root(Inside) { state_dir: \"/run/kb\" }",
            &["the state directory lies inside /run/kb", kept],
            &[
                "give a --state-dir outside /run/kb",
                "/run/kb/owner.0 to /run/kb/owner.7",
            ],
        );
        let sibling = BindError::OtherOwner {
            bdf: "0000:00:06.0".into(),
            state_dir: "/run/kb/owner.0".into(),
            record: OtherRecord::Running,
        };
        let lines = bind_lines(&sibling, &bind, None);
        let named =
            "the record /run/kb/owner.0/mappings, of another owner of the same drive, is of";
        assert!(lines[1].contains(named), "{lines:#?}");
    }

    const NAMED: [(&str, &str); 58] = [
        ("`Lock(", "Lock("),
        ("`OtherOwner {", "OtherOwner { bdf: "),
        ("`RecordChanged {", "RecordChanged { state_dir: "),
        (
            "`AlreadyBound: a mappings record exists in",
            "AlreadyBound: a mappings record exists in ",
        ),
        ("`Request`", "Request"),
        ("`Wc(Kernel)`", "Wc(Kernel)"),
        ("`Wc(Interface(\"<symbol>\"))`", "Wc(Interface(\""),
        ("`Wc(Module(\"<name>\"))`", "Wc(Module(\""),
        ("`Wc(Loaded(\"<name>\"))`", "Wc(Loaded(\""),
        ("`identity: not-found`", "identity: not-found"),
        ("`duplicate`", "identity: duplicate"),
        ("`kind-model`", "identity: kind-model kind="),
        ("`kind-pci`", "identity: kind-pci kind="),
        ("`serial-stated`", "identity: serial-stated kind="),
        ("`serial-missing`", "identity: serial-missing kind="),
        ("`namespaces count=<n>`", "identity: namespaces count="),
        ("`attribute name=<name>`", "identity: attribute name="),
        ("`in-use device=<name>`", "identity: in-use device="),
        (
            "`unverifiable what=<label>`",
            "identity: unverifiable what=",
        ),
        (
            "`substituted namespace=<name>`",
            "identity: substituted namespace=",
        ),
        (
            "`Identity(OpenFile(\"<namespace>\"))`",
            "Identity(OpenFile(\"",
        ),
        ("`Eni(NotFound)`", "Eni(NotFound)"),
        ("`Eni(Primary)`", "Eni(Primary)"),
        ("`Eni(Management)`", "Eni(Management)"),
        ("`NextHop(<ip>)`", "Eni(NextHop("),
        ("`Metadata(\"<path>\")`", "Eni(Metadata(\""),
        ("`Duplicate`", "Eni(Duplicate)"),
        ("`Attribute(\"<name>\")`", "Eni(Attribute(\""),
        ("`NotEna`", "Eni(NotEna)"),
        ("`Unverifiable(\"<what>\")`", "Eni(Unverifiable(\""),
        ("`Neighbor(<ip>)`", "Eni(Neighbor("),
        ("`Limit(\"<what>\")`", "Eni(Limit(\""),
        ("`Changed`", "Changed"),
        ("`Posture`", "Posture"),
        ("`Group`", "Group"),
        ("`Host`", "Host"),
        ("`Io(<error>)`", "Mappings(Io("),
        ("`Format(\"<field>\")`", "Mappings(Format(\""),
        ("`Mappings(Version)`", "Mappings(Version)"),
        ("`Mappings(Instance)`", "Mappings(Instance)"),
        ("`Mappings(Boot)`", "Mappings(Boot)"),
        ("`NotRecorded(<device>)`", "NotRecorded(DeviceState { bdf: "),
        ("`Network(<device>)`", "Network(DeviceState { bdf: "),
        ("`Unrestored((<first>, <second>))`", "Unrestored(("),
        ("`VfioInUse`", "VfioInUse"),
        ("`VfioGroup(\"<step>\")`", "VfioGroup(\""),
        (
            "`<step> failed: <error>; device now <device>` and `<step> did not take effect; device now <device>`",
            "; device now DeviceState { bdf: ",
        ),
        (
            "`inotify-instance bound=fs.inotify.max_user_instances error=<error>`",
            "identity: inotify-instance bound=fs.inotify.max_user_instances error=",
        ),
        ("`EarlierRecord(<unmet>)`", "EarlierRecord("),
        (
            "`Mappings(OtherVersion { record: <n>, build: <m> })`",
            "Mappings(OtherVersion { record: ",
        ),
        ("`OtherVolume {", "OtherVolume { expected: "),
        ("`Names(<refusal>)`", "Eni(Names(NamesRefusal { file: "),
        ("`Unmarked {", "Unmarked { bdf: "),
        ("`Exchanged {", "Exchanged { bdf: "),
        ("`Marked: <refusal>`", "Marked: "),
        ("`Root(<rule>) {", "Root("),
        ("`OtherIdentity {", "OtherIdentity { expected: "),
        (
            "`Unidentified(<device>)`",
            "Unidentified(DeviceState { bdf: ",
        ),
    ];

    const fn named(error: &BindError) -> Result<usize, &'static str> {
        match error {
            BindError::Lock(_) => Ok(0),
            BindError::OtherOwner { .. } => Ok(1),
            BindError::RecordChanged { .. } => Ok(2),
            BindError::AlreadyBound { .. } => Ok(3),
            BindError::Request => Ok(4),
            BindError::Wc(WcError::Kernel(_)) => Ok(5),
            BindError::Wc(WcError::Interface(_)) => Ok(6),
            BindError::Wc(WcError::Module(_)) => Ok(7),
            BindError::Wc(WcError::Loaded(_)) => Ok(8),
            BindError::Wc(
                WcError::Manifest(_) | WcError::ManifestFile { .. } | WcError::ManifestModule(_),
            ) => Err("the binary reads the manifest and prints its refusal on the manifest's line"),
            BindError::Wc(WcError::Mapping | WcError::Unverifiable) => {
                Err("the dataplane's check of a BAR mapping returns it, and no bind or release")
            }
            BindError::Identity(IdentityError::VolumeId | IdentityError::SerialGrammar) => {
                Err("the parser's usage line refuses the value ahead of the binder")
            }
            BindError::Identity(IdentityError::NotFound) => Ok(9),
            BindError::Identity(IdentityError::Duplicate) => Ok(10),
            BindError::Identity(IdentityError::KindModel { .. }) => Ok(11),
            BindError::Identity(IdentityError::KindPci { .. }) => Ok(12),
            BindError::Identity(IdentityError::SerialStated { .. }) => Ok(13),
            BindError::Identity(IdentityError::SerialMissing { .. }) => Ok(14),
            BindError::Identity(IdentityError::Namespaces(_)) => Ok(15),
            BindError::Identity(IdentityError::Attribute(_)) => Ok(16),
            BindError::Identity(IdentityError::InUse(_)) => Ok(17),
            BindError::Identity(IdentityError::Unverifiable(_)) => Ok(18),
            BindError::Identity(IdentityError::InotifyInstance(_)) => Ok(47),
            BindError::Identity(IdentityError::Substituted(_)) => Ok(19),
            BindError::Identity(IdentityError::OpenFile(_)) => Ok(20),
            BindError::Eni(EniError::Id) => {
                Err("the parser's usage line refuses the value ahead of the binder")
            }
            BindError::Eni(EniError::NotFound) => Ok(21),
            BindError::Eni(EniError::Primary) => Ok(22),
            BindError::Eni(EniError::Management) => Ok(23),
            BindError::Eni(EniError::NextHop(_)) => Ok(24),
            BindError::Eni(EniError::Metadata(_)) => Ok(25),
            BindError::Eni(EniError::Duplicate) => Ok(26),
            BindError::Eni(EniError::Attribute(_)) => Ok(27),
            BindError::Eni(EniError::NotEna) => Ok(28),
            BindError::Eni(EniError::Unverifiable(_)) => Ok(29),
            BindError::Eni(EniError::Neighbor(_)) => Ok(30),
            BindError::Eni(EniError::Limit(_)) => Ok(31),
            BindError::Eni(EniError::Names(_)) => Ok(51),
            BindError::IpVersion(_) => Ok(29),
            BindError::Changed => Ok(32),
            BindError::Posture => Ok(33),
            BindError::Group => Ok(34),
            BindError::Host => Ok(35),
            BindError::Mappings(MappingsError::Io(_)) => Ok(36),
            BindError::Mappings(MappingsError::Format(_)) => Ok(37),
            BindError::Mappings(MappingsError::Version) => Ok(38),
            BindError::Mappings(MappingsError::OtherVersion { .. }) => Ok(49),
            BindError::Mappings(MappingsError::Instance) => Ok(39),
            BindError::Mappings(MappingsError::Boot) => Ok(40),
            BindError::EarlierBoot(_) => Ok(40),
            BindError::NotRecorded(_) => Ok(41),
            BindError::Network(_) => Ok(42),
            BindError::Unrestored(_) => Ok(43),
            BindError::VfioInUse => Ok(44),
            BindError::VfioGroup(_) => Ok(45),
            BindError::Step { .. } | BindError::EarlierKept { .. } => Ok(46),
            BindError::EarlierRecord(_) => Ok(48),
            BindError::OtherVolume { .. } => Ok(50),
            BindError::Unmarked { .. } => Ok(52),
            BindError::Exchanged { .. } => Ok(53),
            BindError::Marked(_) => Ok(54),
            BindError::Root { .. } => Ok(55),
            BindError::OtherIdentity { .. } => Ok(56),
            BindError::Unidentified { .. } => Ok(57),
        }
    }

    fn words(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn help_and_step_3() -> (String, String) {
        let runbook = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/runbooks/failover/RB-bind-volume.md"
        );
        let runbook = std::fs::read_to_string(runbook).expect("premise: the bind runbook");
        let step = runbook.split_once("\n### Step 3: Bind\n");
        let step = step.expect("premise: the bind runbook's step 3").1;
        let step = step
            .split_once("\n### Step ")
            .map_or(step, |(step, _)| step);
        (words(HELP), words(step))
    }

    #[test]
    fn every_first_line_of_a_refused_bind_or_release_stands_in_the_help_or_in_step_3_of_the_bind_runbook()
     {
        let (help, step) = help_and_step_3();
        let absent: Vec<&str> = (NAMED.iter().map(|(name, _)| *name))
            .filter(|name| !help.contains(name) && !step.contains(name))
            .collect();
        assert_eq!(
            absent, [""; 0],
            "(the codes that neither the help nor step 3 of the bind runbook names)"
        );
        let state = || DeviceState {
            bdf: "0000:00:1f.0".into(),
            driver: None,
            driver_override: None,
        };
        let hop = Ipv4Addr::new(10, 0, 0, 1);
        let kind = DeviceKind::Nvme;
        let identity = [
            IdentityError::VolumeId,
            IdentityError::SerialGrammar,
            IdentityError::NotFound,
            IdentityError::Duplicate,
            IdentityError::KindModel { kind, read: None },
            IdentityError::KindPci { kind, read: None },
            IdentityError::SerialStated { kind },
            IdentityError::SerialMissing { kind },
            IdentityError::Namespaces(2),
            IdentityError::Attribute("serial"),
            IdentityError::InUse("nvme1n1".into()),
            IdentityError::Unverifiable("canary"),
            IdentityError::InotifyInstance(Some(libc::EMFILE)),
            IdentityError::Substituted("nvme1n1".into()),
            IdentityError::OpenFile("nvme1n1".into()),
        ];
        let eni = [
            EniError::Id,
            EniError::NotFound,
            EniError::Primary,
            EniError::Management,
            EniError::NextHop(hop),
            EniError::Metadata("mac".into()),
            EniError::Duplicate,
            EniError::Attribute("mac"),
            EniError::NotEna,
            EniError::Unverifiable("routes"),
            EniError::Neighbor(hop),
            EniError::Limit("listing"),
            EniError::Names(NamesRefusal {
                file: "/etc/iproute2/rt_protos".into(),
                line: 1,
                row: "a name that spells a number",
            }),
        ];
        let wc = [
            WcError::Kernel(KernelFault::ReleaseUnread {
                approved: "6.1.0-wc".into(),
            }),
            WcError::Interface("iommu"),
            WcError::Module("vfio".into()),
            WcError::Loaded("vfio".into()),
            WcError::Manifest("mode"),
            WcError::ManifestFile {
                step: ManifestStep::Open,
                kind: io::ErrorKind::NotFound,
                os_error: None,
            },
            WcError::ManifestModule(ModuleLine::Form),
            WcError::Mapping,
            WcError::Unverifiable,
        ];
        let mappings = [
            MappingsError::Io(io::ErrorKind::NotFound.into()),
            MappingsError::Format("key"),
            MappingsError::Version,
            MappingsError::OtherVersion {
                record: 3,
                build: 5,
            },
            MappingsError::Instance,
            MappingsError::Boot,
        ];
        let step_of = |error| BindError::Step {
            step: "unbind",
            error,
            state: state(),
        };
        let samples = [
            BindError::Lock(io::ErrorKind::WouldBlock.into()),
            BindError::OtherOwner {
                bdf: "0000:00:1f.0".into(),
                state_dir: "/run/b".into(),
                record: OtherRecord::Running,
            },
            BindError::RecordChanged {
                state_dir: "/run/b".into(),
            },
            already_bound(&bind_request(&[])),
            BindError::Request,
            BindError::Changed,
            BindError::Posture,
            BindError::Group,
            BindError::Host,
            BindError::NotRecorded(state()),
            BindError::Network(state()),
            BindError::Unrestored(Box::new((BindError::Changed, BindError::Host))),
            BindError::VfioInUse,
            BindError::VfioGroup("node"),
            step_of(Some(io::ErrorKind::NotFound.into())),
            step_of(None),
        ]
        .into_iter()
        .chain(identity.map(BindError::Identity))
        .chain(eni.map(BindError::Eni))
        .chain(wc.map(BindError::Wc))
        .chain(mappings.map(BindError::Mappings))
        .chain([
            BindError::IpVersion(io::ErrorKind::NotFound.into()),
            BindError::EarlierBoot(EarlierBoot::BootId),
            BindError::EarlierRecord(EarlierRecord::Devices),
            BindError::EarlierKept {
                error: io::ErrorKind::StorageFull.into(),
                state: state(),
            },
            BindError::OtherVolume {
                expected: VOLUME.into(),
                recorded: None,
            },
            BindError::Unmarked {
                bdf: "0000:00:1f.0".into(),
            },
            BindError::Exchanged {
                bdf: "0000:00:1f.0".into(),
            },
            BindError::Marked(BootMarkRefusal::Current),
            BindError::Root {
                state_dir: "/run/kb".into(),
                rule: RootRule::DriveAlone,
            },
            BindError::OtherIdentity {
                expected: Box::new(RecordIdentity::parse(WHOLE).unwrap()),
                recorded: Box::new(RecordIdentity::parse("eni.id=eni-0123456789abcdef0").unwrap()),
            },
            BindError::Unidentified {
                state: state(),
                shown: Unshown::Nothing(None),
            },
        ]);
        let mut covered = std::collections::BTreeSet::new();
        let mut elsewhere = 0;
        for sample in samples {
            let line = sample.to_string();
            match named(&sample) {
                Ok(row) => {
                    let fragment = NAMED[row].1;
                    let printed = match row {
                        46 => line.contains(fragment),
                        _ => line.starts_with(fragment),
                    };
                    assert!(printed, "row {row}, {fragment:?}: {line}");
                    covered.insert(row);
                }
                Err(why) => {
                    assert!(!why.is_empty(), "{line}");
                    elsewhere += 1;
                }
            }
        }
        assert_eq!(
            (covered.len(), elsewhere),
            (NAMED.len(), 8),
            "(the rows a sample covers, the samples the tool prints on no first line): {covered:?}"
        );
    }

    const OWN: [(&str, &str); 38] = [
        (
            "`owners: <refusal>`",
            "eprintln!(\"kestrike-bind: owners: {}\", printable(&refused));",
        ),
        (
            "`<slip>; give --wc-manifest <file> ...`",
            "\"kestrike-bind: {message}; give --wc-manifest <file> with",
        ),
        (
            "`; --help prints the usage and requirements`",
            "and --other-state-dir <dir>...; --help prints the usage and requirements\"",
        ),
        (
            "`unknown argument <text>`",
            "usage(&format!(\"unknown argument {",
        ),
        (
            "`<option> needs a value`",
            "usage(&format!(\"{name} needs a value\"))",
        ),
        (
            "`<option> needs UTF-8`",
            "usage(&format!(\"{name} needs UTF-8\"))",
        ),
        (
            "`<option> needs` with the grammar of its value",
            "usage(&format!(\"{name} needs {what}\"))",
        ),
        (
            "`<option> needs a path`",
            "usage(&format!(\"{name} needs a path\"))",
        ),
        (
            "`<option> given twice`",
            "usage(&format!(\"{name} given twice\"))",
        ),
        ("`choose one action`", "usage(\"choose one action\")"),
        (
            "`--kind and --serial need --volume`",
            "usage(\"--kind and --serial need --volume\")",
        ),
        (
            "`--volume with --serial needs vol or vol- followed by 1 to 17 lowercase hexadecimal digits`",
            "\"--volume with --serial needs vol or vol- followed by 1 to 17 lowercase hexadecimal digits\",",
        ),
        (
            "`--wc-manifest is required`",
            "usage(\"--wc-manifest is required\")",
        ),
        (
            "`--earlier-boot takes no --help and no --version`",
            "usage(\"--earlier-boot takes no --help and no --version\")",
        ),
        (
            "`format-set takes no argument`",
            "usage(\"format-set takes no argument\")",
        ),
        (
            "`the help text: <error>`",
            "\"kestrike-bind: the help text: {error}\"",
        ),
        ("`must run as root`", "\"kestrike-bind: must run as root\""),
        (
            "`must run in the host's PID namespace`",
            "\"kestrike-bind: must run in the host's PID namespace\"",
        ),
        (
            "`cannot identify the PID namespace: <error>`",
            "\"kestrike-bind: cannot identify the PID namespace: {error}\"",
        ),
        (
            "`<path> must be root's or the owner's, writable by them alone, on a local file system type`",
            "eprintln!(\"kestrike-bind: {line}\");",
        ),
        (
            "`the state directory \"<directory>\" does not stand, and a release makes none`",
            "\"the state directory {named} does not stand, and a release makes none\"",
        ),
        (
            "`the directory \"<parent>\" above the state directory \"<directory>\" does not stand, and a bind makes the state directory alone`",
            "\"the directory {parent} above the state directory {named} does not stand, and a bind",
        ),
        ("`<path>: <error>`", "eprintln!(\"kestrike-bind: {line}\");"),
        (
            "`write-combining manifest <file>: Manifest(\"<what>\")`",
            "\"kestrike-bind: write-combining manifest {}: {error}\",",
        ),
        (
            "`<file> must be root-owned and writable by root only`",
            "\"kestrike-bind: {} must be root-owned and writable by root only\",",
        ),
        (
            "`instance metadata: <error>`",
            "\"kestrike-bind: instance metadata: {error}\"",
        ),
        (
            "`owner lock: <report>`",
            "format!(\"kestrike-bind: owner lock: {kept}\\n\")",
        ),
        (
            "`identity: asked again what=<cause> count=<n>`",
            "\"kestrike-bind: identity: asked again what={cause} count={count}\\n\"",
        ),
        ("`kestrike-bind: cause:`", "\"kestrike-bind: cause: {}\""),
        ("`kestrike-bind: remedy:`", "\"kestrike-bind: remedy: {}\""),
        ("`bound`", "format!(\"bound {mappings:?}\")"),
        ("`released`", "\"released\".to_owned()"),
        (
            "`skipped the controller <address>, whose PCI function has left the host, and removed the record`",
            "\"skipped the {function} {bdf}, whose PCI function has left the host{taken}, and removed the record\"",
        ),
        (
            "`cleared the record of the earlier boot <boot>`",
            "format!(\"cleared the record of the earlier boot {boot}\")",
        ),
        (
            "`nothing to release: the state directory \"<directory>\" holds no mappings record`",
            "\"nothing to release: the state directory {} holds no mappings record\",",
        ),
        (
            "`move-kept: <count> moved; \"<dir>\" synced`",
            "format!(\"move-kept: {moved} moved; {} synced\\n\", escaped(state_dir))",
        ),
        (
            "`move-kept: refused, nothing moved`",
            "\"kestrike-bind: move-kept: refused, nothing moved\\n\"",
        ),
        (
            "`move-kept: stopped after <count> renames with its directory syncs incomplete`",
            "kestrike-bind: move-kept: stopped after {moved} renames with its directory syncs incomplete\\n\"",
        ),
    ];

    #[test]
    fn every_line_the_binary_prints_itself_stands_in_the_help_or_in_step_3_of_the_bind_runbook() {
        let (help, step) = help_and_step_3();
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/bin/kestrike-bind.rs");
        let source = std::fs::read_to_string(source).expect("premise: the binary's source");
        let production = source.split_once("\nmod tests {");
        let production = words(production.expect("premise: the binary's cases").0);
        let unnamed: Vec<&str> = (OWN.iter())
            .filter(|(name, _)| !help.contains(name) && !step.contains(name))
            .map(|(name, _)| *name)
            .collect();
        let unprinted: Vec<&str> = (OWN.iter())
            .filter(|(_, printed)| !production.contains(printed))
            .map(|(_, printed)| *printed)
            .collect();
        assert_eq!(
            (unnamed, unprinted),
            (Vec::new(), Vec::new()),
            "(the lines that neither the help nor step 3 of the bind runbook names, the lines the binary's \
             source no longer prints)"
        );
        assert_eq!(
            (
                production.matches("eprintln!(").count(),
                production.matches("usage(").count(),
                production
                    .matches("usage(&format!(\"{name} needs UTF-8\"))")
                    .count(),
            ),
            (11, 17, 1),
            "(the binary's sites of a line on standard error, of a usage line with its definition, and of a \
             value outside UTF-8): a new site names its line in the list above and in the help"
        );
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
            let parsed = devices(args.map(OsString::from))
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
        scenario: impl AsRef<std::ffi::OsStr>,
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
        scenario: impl AsRef<std::ffi::OsStr>,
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
            "failed" | "asked again and failed" => Err("the release refused".to_owned()),
            _ => Ok("released".to_owned()),
        };
        let asked: &[&str] = match scenario.as_str() {
            "asked again" => &["loops"],
            "asked again and failed" => &["loops", "rings-listing", "processes-listing"],
            _ => &[],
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
        let status = ended(result, kept, asked, probe);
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
        for scenario in [
            "released",
            "failed",
            "asked again",
            "asked again and failed",
        ] {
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
        let asked = |cause: &str, count: u32| {
            format!("kestrike-bind: identity: asked again what={cause} count={count}\n")
        };
        assert_eq!(
            seen,
            [
                (Some(0), true, kept.to_owned()),
                (
                    Some(1),
                    false,
                    format!("{kept}kestrike-bind: the release refused\n")
                ),
                (Some(0), true, format!("{kept}{}", asked("loops", 1))),
                (
                    Some(1),
                    false,
                    format!(
                        "{kept}{}{}{}kestrike-bind: the release refused\n",
                        asked("loops", 1),
                        asked("rings-listing", 2),
                        asked("processes-listing", 3)
                    )
                ),
            ],
            "(the status, the verdict, standard error's lines)"
        );
    }

    fn refused_in_the_child() -> ! {
        let status = match std::env::var(REPORT_CHILD).as_deref() {
            Ok("a release over a record of another boot") => {
                let error = BindError::EarlierBoot(EarlierBoot::BootId);
                let unread = EniClasses::default();
                reported(
                    Err(error),
                    KEPT,
                    vec![],
                    &release_request(&[]),
                    None,
                    &unread,
                )
            }
            Ok("a bind whose module file differs from its line") => {
                let manifest = approving("module=vfio_pci:/m/vfio_pci.ko:ab12:CD34\n");
                let error = BindError::Wc(WcError::Module("vfio_pci".into()));
                let (bind, unread) = (bind_request(&[]), EniClasses::default());
                reported(Err(error), [""; 0], vec![], &bind, Some(&manifest), &unread)
            }
            Ok("a bind whose capture read a rule that names the ENI") => {
                let error = BindError::Eni(EniError::Unverifiable("rules"));
                let classes = EniClasses {
                    rules: class(&["32765: from 10.0.1.5 lookup 10001"], true),
                    ..EniClasses::default()
                };
                reported(Err(error), [""; 0], vec![], &eni_request(), None, &classes)
            }
            Ok("a bind with --earlier-boot over a record of this boot") => {
                let error = BindError::EarlierRecord(EarlierRecord::ThisBoot);
                let (word, unread) = (bind_request(&["--earlier-boot"]), EniClasses::default());
                reported(Err(error), [""; 0], vec![], &word, None, &unread)
            }
            other => panic!("premise: a scenario of this case: {other:?}"),
        };
        std::process::exit(i32::from(status))
    }

    fn refused(id: &str, scenario: &str) -> (Option<i32>, String, String) {
        let (reader, writer) = pipe();
        let (status, stdout) = child(id, scenario, writer);
        let mut printed = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut printed).unwrap();
        (status.code(), stdout, printed)
    }

    #[test]
    fn a_refused_release_prints_its_first_line_its_cause_and_its_remedy_behind_the_kept_lines() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            refused_in_the_child();
        }
        let id = "tests::a_refused_release_prints_its_first_line_its_cause_and_its_remedy_behind_the_kept_lines";
        let (status, stdout, printed) = refused(id, "a release over a record of another boot");
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(status, Some(1), "{printed}");
        assert!(!stdout.contains("released"), "{stdout}");
        assert_eq!(lines.len(), 5, "{printed}");
        assert_eq!(
            lines[..3].join("\n") + "\n",
            format!("{KEPT_LINES}kestrike-bind: Mappings(Boot)\n"),
            "{printed}"
        );
        assert!(
            lines[3].starts_with(
                "kestrike-bind: cause: the record /run/kb/mappings holds another boot ID"
            ),
            "{printed}"
        );
        assert!(
            lines[4].starts_with("kestrike-bind: remedy: ") && printed.ends_with("in place\n"),
            "{printed}"
        );
    }

    #[test]
    fn a_refused_bind_with_earlier_boot_exits_1_with_no_line_on_standard_output() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            refused_in_the_child();
        }
        let id = "tests::a_refused_bind_with_earlier_boot_exits_1_with_no_line_on_standard_output";
        let scenario = "a bind with --earlier-boot over a record of this boot";
        let (status, stdout, printed) = refused(id, scenario);
        assert_eq!(status, Some(1), "{printed}");
        for line in ["cleared the record", "bound "] {
            assert!(!stdout.contains(line), "{stdout}");
        }
        assert!(
            printed.starts_with("kestrike-bind: EarlierRecord(ThisBoot)\n"),
            "{printed}"
        );
    }

    fn verdict_printed(id: &str, released: Released) -> (Option<i32>, Option<String>, String) {
        if std::env::var_os(REPORT_CHILD).is_some() {
            let unread = EniClasses::default();
            let status = reported(
                Ok(verdict(released)),
                [""; 0],
                vec![],
                &release_request(&[]),
                None,
                &unread,
            );
            std::process::exit(i32::from(status))
        }
        let (reader, writer) = pipe();
        let (status, stdout) = child(id, "verdict", writer);
        let mut errors = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut errors).unwrap();
        let verdict_line = stdout.rsplit_once(" ... ").map(|(_, line)| line.to_owned());
        (status.code(), verdict_line, errors)
    }

    #[test]
    fn a_release_that_cleared_prints_the_clear_s_line_on_standard_output_and_exits_0() {
        const EARLIER: &str = "6f2a9a1c-0000-4000-8000-000000000001";
        let id =
            "tests::a_release_that_cleared_prints_the_clear_s_line_on_standard_output_and_exits_0";
        let boot = EARLIER.to_owned();
        assert_eq!(
            verdict_printed(id, Released::Cleared { boot }),
            (
                Some(0),
                Some(format!(
                    "cleared the record of the earlier boot {EARLIER}\n"
                )),
                String::new()
            ),
            "(the status, standard output behind the harness's own words, standard error)"
        );
        assert_eq!(verdict(Released::Restored), "released");
    }

    #[test]
    fn a_release_that_skipped_a_left_controller_prints_the_skip_s_line_on_standard_output_and_exits_0()
     {
        let id = "tests::a_release_that_skipped_a_left_controller_prints_the_skip_s_line_on_standard_output_and_exits_0";
        let left = |bdf: &str, eni, taken| {
            let bdf = bdf.to_owned();
            Left { bdf, eni, taken }
        };
        let controller = vec![left("0000:00:1f.0", false, false)];
        let line = "skipped the controller 0000:00:1f.0, whose PCI function has left the host, and removed the record\n";
        assert_eq!(
            verdict_printed(id, Released::Skipped { left: controller }),
            (Some(0), Some(line.to_owned()), String::new()),
            "(the status, standard output behind the harness's own words, standard error)"
        );
        let both = vec![
            left("0000:00:1f.0", false, true),
            left("0000:00:06.0", true, false),
        ];
        assert_eq!(
            verdict(Released::Skipped { left: both }),
            "skipped the controller 0000:00:1f.0, whose PCI function has left the host and whose address another PCI function holds, and removed the record\n\
             skipped the network interface 0000:00:06.0, whose PCI function has left the host, and removed the record"
        );
        let interface = vec![left("0000:00:06.0", true, true)];
        assert_eq!(
            verdict(Released::Skipped { left: interface }),
            "skipped the network interface 0000:00:06.0, whose PCI function has left the host and whose address another PCI function holds, and removed the record"
        );
    }

    #[test]
    fn a_refused_bind_prints_the_cause_that_the_line_of_its_manifest_gives() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            refused_in_the_child();
        }
        let id = "tests::a_refused_bind_prints_the_cause_that_the_line_of_its_manifest_gives";
        let scenario = "a bind whose module file differs from its line";
        let (status, stdout, printed) = refused(id, scenario);
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(status, Some(1), "{printed}");
        assert!(!stdout.contains("bound"), "{stdout}");
        assert_eq!(
            lines.first().copied(),
            Some("kestrike-bind: Wc(Module(\"vfio_pci\"))"),
            "{printed}"
        );
        assert_eq!(lines.len(), 3, "{printed}");
        assert!(
            lines[1].starts_with(
                "kestrike-bind: cause: the file /m/vfio_pci.ko of the module=vfio_pci: line of \
                 /etc/kestrike/wc.manifest could not be read, its SHA-256 is not ab12"
            ),
            "{printed}"
        );
        assert!(
            lines[2].starts_with("kestrike-bind: remedy: install the approving deployment's file"),
            "{printed}"
        );
    }

    #[test]
    fn a_refused_eni_bind_prints_the_classes_its_capture_read() {
        if std::env::var_os(REPORT_CHILD).is_some() {
            refused_in_the_child();
        }
        let id = "tests::a_refused_eni_bind_prints_the_classes_its_capture_read";
        let scenario = "a bind whose capture read a rule that names the ENI";
        let (status, stdout, printed) = refused(id, scenario);
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(status, Some(1), "{printed}");
        assert!(!stdout.contains("bound"), "{stdout}");
        assert_eq!(lines.len(), 3, "{printed}");
        assert_eq!(lines[0], "kestrike-bind: Eni(Unverifiable(\"rules\"))");
        assert!(
            lines[1].ends_with(
                "main-table default routes: unread; routes of other tables: unread; rules that \
                 name it: 32765: from 10.0.1.5 lookup 10001"
            ),
            "{printed}"
        );
        assert!(
            lines[2].starts_with("kestrike-bind: remedy: escalate with this output"),
            "{printed}"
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
            let result = released.map(verdict);
            std::process::exit(i32::from(ended(
                result,
                located(&kept, Path::new(&dir)),
                [""; 0],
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
        std::process::exit(i32::from(ended(result, [""; 0], [""; 0], one_pipe)))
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

    /// The child sets each of the three signals to its default disposition, which ends a process, and sends each to
    /// itself behind [`outlast_signals`] and ahead of its verdict.
    #[test]
    fn a_hangup_an_interrupt_and_a_termination_leave_the_verdict_and_the_exit_status() {
        const SIGNALS: [libc::c_int; 3] = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM];
        if std::env::var_os(REPORT_CHILD).is_some() {
            // SAFETY: `SIG_DFL` selects the kernel's default disposition, and each call changes the disposition of one
            // signal of this process.
            let ready = (SIGNALS.into_iter())
                .all(|signal| unsafe { libc::signal(signal, libc::SIG_DFL) } != libc::SIG_ERR);
            assert!(ready, "premise: each signal at its default disposition");
            outlast_signals();
            for signal in SIGNALS {
                // SAFETY: sends one signal to this process and touches no memory.
                assert_eq!(unsafe { libc::kill(libc::getpid(), signal) }, 0);
            }
            released_in_the_child();
        }
        let id =
            "tests::a_hangup_an_interrupt_and_a_termination_leave_the_verdict_and_the_exit_status";
        let (status, stdout) = child(id, "signals", std::process::Stdio::null());
        assert_eq!(status.code(), Some(0), "{OBSERVED}: {status}: {stdout}");
        assert!(stdout.contains("released\n"), "{stdout}");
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
            (writer, false, true),
            (writer, true, true),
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
                Reaped::Ended,
                Reaped::Killed(3),
            ],
            "a failed wait, a failed wait past the deadline, an exit, a stop, a running writer, one past \
             the deadline, an exit that the wait reaped at or behind the deadline, and a stop read there"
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

    fn state_scratch(name: &str) -> PathBuf {
        let home = std::env::var_os("HOME")
            .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from);
        let base = home.join(".tmp/kestrike-bind-tests");
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        let owner = unsafe { libc::geteuid() };
        kestrike::bind::prepare_state_dir(&base, owner)
            .expect("premise: a private base of this user");
        let dir = base.join(format!("state-{}-{name}", std::process::id()));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&dir)
            .expect("premise: a fresh directory of this case");
        dir
    }

    fn asked_at(state_dir: &Path, release: bool) -> Arguments {
        let mut arguments = match release {
            true => release_request(&[]),
            false => bind_request(&[]),
        };
        arguments.state_dir = state_dir.to_owned();
        arguments
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_release_of_a_directory_that_holds_no_record_says_so_on_standard_output_and_exits_0() {
        if let Some(dir) = std::env::var_os(REPORT_CHILD) {
            let arguments = request(&["--release", "--state-dir", dir.to_str().unwrap()]);
            let binder = Binder {
                host: Host::system(),
                kernel: SysfsKernel,
                state_dir: arguments.state_dir.clone(),
            };
            let (result, kept) = released_line(&binder, &arguments);
            let report = located(&kept, &arguments.state_dir);
            let classes = EniClasses::default();
            std::process::exit(i32::from(reported(
                result,
                report,
                vec![],
                &arguments,
                None,
                &classes,
            )))
        }
        let id = "tests::a_release_of_a_directory_that_holds_no_record_says_so_on_standard_output_and_exits_0";
        let dir = state_scratch("nothing");
        let ran = ["kb \u{a0}", "linked"].map(|name| {
            let state = dir.join(name);
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(&state)
                .expect("premise: a fresh state directory");
            if name == "linked" {
                std::os::unix::fs::symlink(state.join("absent"), state.join("mappings")).unwrap();
            }
            let (reader, writer) = pipe();
            let (status, stdout) = child(id, state.to_str().unwrap(), writer);
            let mut errors = String::new();
            std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut errors).unwrap();
            let first = errors.lines().next().map(str::to_owned);
            (status.code(), stdout, first, entries(&state))
        });
        std::fs::remove_dir_all(&dir).unwrap();
        let said = format!(
            "nothing to release: the state directory \"{}/kb \\xc2\\xa0\" holds no mappings record\n",
            dir.display()
        );
        let [(status, stdout, first, left), linked] = ran;
        assert_eq!(
            (status, stdout.ends_with(&said), first, left),
            (Some(0), true, None, Vec::<String>::new()),
            "(status, standard output ends with the line, the first line of standard error, the \
             directory's entries) of a release whose directory holds no record: {stdout:?}"
        );
        let (status, stdout, first, left) = linked;
        assert_eq!(
            (status, stdout.contains("nothing to release"), left),
            (
                Some(1),
                false,
                vec!["bind.lock".to_owned(), "mappings".to_owned()]
            ),
            "a link at the record's name is a refusal: {first:?}"
        );
        assert!(
            first.is_some_and(|line| line.starts_with("kestrike-bind: Mappings(Io(")),
            "the refusal's first line names the record's read"
        );
    }

    /// A release that names a volume or the identity of its record, over a state directory that holds no record,
    /// compared nothing. The tool's release refuses it at exit status 1 with the line of the record's read, its
    /// cause and its remedy, prints no `nothing to release` line and leaves the lock file as the directory's one
    /// entry. The case above is its control: the release of such a directory that names neither ends at 0 with
    /// that line. A tool whose named release took the path of a release that names none would end this
    /// case at 0 with the control's line.
    #[test]
    fn a_named_release_of_a_directory_that_holds_no_record_is_refused_at_1_and_says_nothing_to_release_nowhere()
     {
        if let Some(dir) = std::env::var_os(REPORT_CHILD) {
            let state = PathBuf::from(dir);
            let named = match state
                .parent()
                .is_some_and(|above| above.ends_with("record"))
            {
                true => ["--record", WHOLE],
                false => ["--volume", VOLUME],
            };
            let words = ["--release", named[0], named[1], "--state-dir"];
            let arguments =
                devices((words.into_iter().map(OsString::from)).chain([state.into_os_string()]))
                    .expect("premise: a valid request");
            let binder = Binder {
                host: Host::system(),
                kernel: SysfsKernel,
                state_dir: arguments.state_dir.clone(),
            };
            let (result, kept) = released_line(&binder, &arguments);
            let report = located(&kept, &arguments.state_dir);
            let classes = EniClasses::default();
            std::process::exit(i32::from(reported(
                result,
                report,
                vec![],
                &arguments,
                None,
                &classes,
            )))
        }
        let id = "tests::a_named_release_of_a_directory_that_holds_no_record_is_refused_at_1_and_says_nothing_to_release_nowhere";
        let dir = state_scratch("named-nothing");
        for named in ["volume", "record"] {
            // A name with a byte outside printable ASCII: the cause prints it escaped.
            let state = dir.join(named).join("kb \u{a0}");
            for made in [dir.join(named), state.clone()] {
                std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                    .create(made)
                    .expect("premise: a fresh state directory");
            }
            let (reader, writer) = pipe();
            let (status, stdout) = child(id, &state, writer);
            let mut errors = String::new();
            std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut errors).unwrap();
            let left = entries(&state);
            let lines: Vec<&str> = errors.lines().collect();
            assert_eq!(
                (status.code(), stdout.contains("nothing to release"), left),
                (Some(1), false, vec!["bind.lock".to_owned()]),
                "(status, standard output holds the line of a directory with no record, the directory's \
             entries) of a release that names a {named}: {stdout:?}, {lines:#?}"
            );
            assert_eq!(lines.len(), 3, "{lines:#?}");
            assert!(
                lines[0].starts_with("kestrike-bind: Mappings(Io(")
                    && lines[0].contains("NotFound"),
                "the refusal's first line names the record's read: {lines:#?}"
            );
            let shown = escaped_path(&state).to_string();
            assert!(shown.ends_with("/kb \\xc2\\xa0"), "{shown}");
            assert_eq!(
                lines[1..],
                [
                    format!(
                        "kestrike-bind: cause: the state directory {shown} holds no record named mappings"
                    ),
                    "kestrike-bind: remedy: give --state-dir the directory the bind was made with"
                        .to_owned(),
                ]
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A release that names a volume or its record's identity reaches its comparison through
    /// `released_line`, the one way every release of the tool takes. Each row's state directory holds a
    /// whole record of another volume, of the instance that the case's host shows, and its parsed
    /// request names [`VOLUME`]: with `--volume` over a record of the host's boot, the tool's release
    /// refuses with `OtherVolume`, and with `--record` over a record of an earlier boot, which a release
    /// holds to no manifest, with `OtherIdentity`. Each refusal names both sides and leaves the record's
    /// bytes and the directory's entries as they stood. A `released_line` that handed a named request to
    /// the release that names none would pass the comparison by: it would answer the first row for the
    /// manifest's kernel, which this host does not show, and the second for a device lock or a device.
    ///
    /// The host is two scratch trees, since the cover rule takes `sys` and `proc` each from a mount of
    /// its own: `sys` stands beside the state directories, and `proc`, with the mount table, under the
    /// first of the scratch base and `/dev/shm` that stands on another mount.
    #[test]
    fn a_named_release_meets_a_record_of_another_volume_through_the_tool_s_release() {
        use std::os::fd::AsRawFd as _;
        const OTHER: &str = "vol-0fedcba9876543210";
        let mount_of = |dir: &Path| -> u64 {
            let held = std::fs::File::open(dir).unwrap();
            let info = format!("/proc/self/fdinfo/{}", held.as_raw_fd());
            let info = std::fs::read_to_string(info).unwrap();
            (info.lines())
                .find_map(|line| line.strip_prefix("mnt_id:\t"))
                .expect("premise: procfs reports the descriptor's mount ID")
                .parse()
                .unwrap()
        };
        let made = |path: &Path| {
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(path)
                .expect("premise: a fresh directory of this case");
        };
        let file = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let near = state_scratch("named-other");
        let bases = [
            std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from),
            PathBuf::from("/dev/shm"),
        ];
        let apart = (bases.iter())
            .find(|base| base.is_dir() && mount_of(base) != mount_of(&near))
            .expect("premise: a scratch directory on another mount than the state directory's");
        let far = apart.join(format!("kestrike-bind-named-other-{}", std::process::id()));
        made(&far);
        let (sys, proc) = (near.join("sys"), far.join("proc"));
        let (instance, boot) = (
            "i-0123456789abcdef0",
            "6f2a9a1c-0000-4000-8000-000000000001",
        );
        let tag = sys.join("devices/virtual/dmi/id/board_asset_tag");
        file(tag, &format!("{instance}\n"));
        file(proc.join("sys/kernel/random/boot_id"), &format!("{boot}\n"));
        // Each base's record carries the ID of the mount that holds the base, and the root's record
        // and the parent the table omits take the next two numbers.
        let (on_sys, on_proc) = (mount_of(&sys), mount_of(&proc));
        let (on_root, omitted) = (on_sys.max(on_proc) + 1, on_sys.max(on_proc) + 2);
        let table = format!(
            "{on_root} {omitted} 0:20 / / rw - xfs /dev/nvme0n1p1 rw\n\
             {on_sys} {omitted} 0:21 / {} rw - sysfs sysfs rw\n\
             {on_proc} {omitted} 0:22 / {} rw - proc proc rw\n",
            std::fs::canonicalize(&sys).unwrap().display(),
            std::fs::canonicalize(&proc).unwrap().display(),
        );
        file(proc.join("thread-self/mountinfo"), &table);
        let host = Host {
            sys,
            proc,
            dev: near.join("dev"),
            root: PathBuf::from("/"),
        };
        let shown = host.shown_instance_and_boot();
        let earlier = "6f2a9a1c-0000-4000-8000-000000000000";
        let asked = "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0";
        let rows = [
            (
                "volume",
                ["--volume", VOLUME],
                boot,
                format!("OtherVolume {{ expected: {VOLUME:?}, recorded: Some({OTHER:?}) }}"),
            ),
            (
                "record",
                ["--record", asked],
                earlier,
                format!(
                    "OtherIdentity {{ expected: {asked:?}, recorded: \
                     \"nvme.volume={OTHER},nvme.bdf=0000:00:1f.0\" }}"
                ),
            ),
        ];
        let mut ended = Vec::new();
        for (name, named, recorded, refusal) in rows {
            let state = near.join(name);
            made(&state);
            let record = state.join("mappings");
            let text = format!(
                "nvme.pci=1d0f:8061\nnvme.serial=vol0fedcba9876543210\nnvme.kind=ebs\n\
                 nvme.original_override=\nnvme.original_driver=nvme\nnvme.capacity=68719476736\n\
                 nvme.sector_size=512\nnvme.nsid=1\nnvme.bdf=0000:00:1f.0\nnvme.volume={OTHER}\n\
                 wc.modules=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n\
                 wc.patch=wc-1\nwc.config_sha256={}\nwc.kernel=6.1.0-wc\nboot={recorded}\n\
                 instance={instance}\nformat=4\n",
                "b".repeat(64),
                "a".repeat(64),
            );
            std::fs::write(&record, &text).unwrap();
            std::fs::set_permissions(&record, std::os::unix::fs::PermissionsExt::from_mode(0o600))
                .unwrap();
            let words = ["--release", named[0], named[1], "--state-dir"];
            let arguments = devices(
                (words.into_iter().map(OsString::from)).chain([state.clone().into_os_string()]),
            )
            .expect("premise: a valid request");
            let binder = Binder {
                host: host.clone(),
                kernel: SysfsKernel,
                state_dir: arguments.state_dir.clone(),
            };
            let (released, kept) = released_line(&binder, &arguments);
            let left = (
                std::fs::read_to_string(&record).ok(),
                entries(&state),
                kept.len(),
            );
            let stood = (
                Some(text),
                vec!["bind.lock".to_owned(), "mappings".to_owned()],
                0,
            );
            ended.push((
                name,
                (released.map_err(|refused| refused.to_string()), left),
                (Err(refusal), stood),
            ));
        }
        std::fs::remove_dir_all(&near).unwrap();
        std::fs::remove_dir_all(&far).unwrap();
        assert_eq!(
            shown,
            Some((instance.to_owned(), boot.to_owned())),
            "premise: the scratch host shows the instance and the boot of the case's records"
        );
        let unmet: Vec<_> = (ended.into_iter())
            .filter(|(_, ended, expected)| ended != expected)
            .collect();
        assert!(
            unmet.is_empty(),
            "each of these rows ended in another way than its refusal with the record's bytes, the \
             directory's entries and no kept staging entry, as (name, (result, left), expected): \
             {unmet:?}"
        );
    }

    #[test]
    fn a_release_of_a_state_directory_that_does_not_stand_is_refused_by_name_and_makes_nothing() {
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        let owner = unsafe { libc::geteuid() };
        let dir = state_scratch("release");
        let mistyped = dir.join("above").join("kb \u{a0}");
        let refused = state_dir_ready(&asked_at(&mistyped, true), owner);
        let made = entries(&dir);
        let stands = dir.join("stands");
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(&stands)
            .unwrap();
        let admitted = state_dir_ready(&asked_at(&stands, true), owner).map_err(|(line, _)| line);
        let within = entries(&stands);
        let file = dir.join("file");
        std::fs::write(&file, b"").unwrap();
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .unwrap();
        let a_file = state_dir_ready(&asked_at(&file, true), owner);
        std::fs::remove_dir_all(&dir).unwrap();
        let (_, no_directory) = a_file.expect_err("a release of a regular file");
        let no_directory =
            no_directory.expect("a cause and a remedy for a state directory that is a file");
        assert!(
            no_directory.cause.ends_with("exists and is no directory")
                && no_directory.remedy == HELD,
            "{no_directory:?}"
        );
        let (line, slip) = refused.expect_err("a release of an absent directory");
        assert_eq!(
            line,
            format!(
                "the state directory \"{}/above/kb \\xc2\\xa0\" does not stand, and a release makes none",
                dir.display()
            )
        );
        assert!(slip.is_some_and(|slip| slip.remedy == HELD));
        assert_eq!(
            (made, admitted, within),
            (Vec::<String>::new(), Ok(()), Vec::<String>::new()),
            "(the entries the refused release left, a release of a directory that stands, its entries)"
        );
    }

    #[test]
    fn a_bind_makes_the_last_component_of_its_state_directory_and_refuses_a_missing_parent_by_name()
    {
        use std::os::unix::fs::PermissionsExt as _;
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        let owner = unsafe { libc::geteuid() };
        let dir = state_scratch("bind");
        let below = dir.join("above").join("kb\r");
        let refused = state_dir_ready(&asked_at(&below, false), owner);
        let made = entries(&dir);
        let last = dir.join("kb");
        let ready = state_dir_ready(&asked_at(&last, false), owner).map_err(|(line, _)| line);
        let mode = std::fs::metadata(&last)
            .map(|meta| meta.permissions().mode() & 0o7777)
            .ok();
        let after = entries(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let (line, slip) = refused.expect_err("a bind under a missing parent");
        assert_eq!(
            line,
            format!(
                "the directory \"{0}/above\" above the state directory \"{0}/above/kb\\r\" does not stand, \
                 and a bind makes the state directory alone",
                dir.display()
            )
        );
        assert!(slip.is_some());
        assert_eq!(
            (made, ready, mode, after),
            (
                Vec::<String>::new(),
                Ok(()),
                Some(0o700),
                vec!["kb".to_owned()]
            ),
            "(the entries the refused bind left, a bind under a parent that stands, the mode of the directory \
             it made, the entries afterwards)"
        );
    }

    #[test]
    fn the_help_s_table_of_exit_statuses_is_the_table_the_program_returns() {
        let listed = help_statuses(HELP);
        assert_eq!(
            listed,
            [
                (GO, "go"),
                (STOP, "stop"),
                (USAGE, "usage"),
                (AGAIN, "again")
            ],
            "the rows of the help's table"
        );
        assert_eq!((GO, STOP, USAGE, AGAIN), (0, 1, 2, 75));
        let lock = |kind: io::ErrorKind| Err(BindError::Lock(kind.into()));
        let (by_hand, at_boot) = (bind_request(&[]), bind_request(&["--earlier-boot"]));
        let exit_status = |result: &Result<String, BindError>| exit_status(result, &by_hand);
        let release = release_request(&[]);
        let released = [
            super::exit_status(&Ok("released".to_owned()), &release),
            super::exit_status(&lock(io::ErrorKind::WouldBlock), &release),
            super::exit_status(&Err(BindError::Changed), &release),
        ];
        assert_eq!(
            released,
            [GO, STOP, STOP],
            "a release: (one that completes, a held lock, a changed address)"
        );
        let returned = [
            exit_status(&Ok("bound".to_owned())),
            exit_status(&lock(io::ErrorKind::WouldBlock)),
            exit_status(&lock(io::ErrorKind::PermissionDenied)),
            exit_status(&Err(BindError::Lock(io::Error::other(
                "the lock's name moved",
            )))),
            exit_status(&Err(BindError::AlreadyBound {
                state_dir: PathBuf::from("/run/kb"),
                requested_volume: Some(VOLUME.to_owned()),
            })),
            exit_status(&Err(BindError::Changed)),
        ];
        assert_eq!(
            returned,
            [GO, AGAIN, STOP, STOP, STOP, STOP],
            "(a bind that completes, a held lock, a lock refused for its owner, a lock whose name moved, a \
             standing record, a changed address)"
        );
        let identity = |error: IdentityError| Err(BindError::Identity(error));
        let waited_for = [
            identity(IdentityError::NotFound),
            identity(IdentityError::Namespaces(0)),
            identity(IdentityError::Unverifiable("rings-listing")),
            identity(IdentityError::Unverifiable("processes-listing")),
        ];
        let stopped = [
            identity(IdentityError::Duplicate),
            identity(IdentityError::Namespaces(2)),
            identity(IdentityError::Unverifiable("rings-moving")),
            identity(IdentityError::Unverifiable("loops")),
            identity(IdentityError::InUse("nvme1n1".to_owned())),
            Err(BindError::Eni(EniError::NotFound)),
            Err(BindError::EarlierRecord(EarlierRecord::ThisBoot)),
        ];
        for (word, arguments, expected) in [
            ("no word", &by_hand, STOP),
            ("--earlier-boot", &at_boot, AGAIN),
        ] {
            for refusal in &waited_for {
                assert_eq!(
                    super::exit_status(refusal, arguments),
                    expected,
                    "{word}: {refusal:?}"
                );
            }
            for refusal in &stopped {
                assert_eq!(
                    super::exit_status(refusal, arguments),
                    STOP,
                    "{word}: {refusal:?}"
                );
            }
        }
        assert_eq!(
            [
                super::exit_status(&Ok("bound".to_owned()), &at_boot),
                super::exit_status(&lock(io::ErrorKind::WouldBlock), &at_boot),
                super::exit_status(&Err(BindError::Changed), &at_boot),
            ],
            [GO, AGAIN, STOP],
            "--earlier-boot: (a bind that completes, a held lock, a changed address)"
        );
        let beside = Err(BindError::Lock(io::Error::new(
            io::ErrorKind::WouldBlock,
            kestrike::bind::DirectoryLockRefusal,
        )));
        assert_eq!(
            [&by_hand, &at_boot, &release].map(|arguments| super::exit_status(&beside, arguments)),
            [AGAIN, AGAIN, STOP],
            "another holder of the directory's own lock: (a bind, a bind with --earlier-boot, a release)"
        );
        let metadata = [
            io::ErrorKind::TimedOut,
            io::ErrorKind::ConnectionRefused,
            io::ErrorKind::HostUnreachable,
            io::ErrorKind::NetworkUnreachable,
            io::ErrorKind::NetworkDown,
            io::ErrorKind::InvalidData,
            io::ErrorKind::PermissionDenied,
        ]
        .map(|kind| metadata_status(&kind.into()));
        assert_eq!(metadata, [AGAIN, AGAIN, AGAIN, AGAIN, AGAIN, STOP, STOP]);
        assert_eq!(
            format!("{:?}", usage("choose one action")),
            format!("{:?}", ExitCode::from(USAGE))
        );
    }

    #[test]
    fn a_full_file_system_at_the_unit_s_bind_ends_with_the_status_of_a_retry() {
        let state = || DeviceState {
            bdf: "0000:00:1f.0".into(),
            driver: Some("nvme".into()),
            driver_override: None,
        };
        let error = |errno| io::Error::from_raw_os_error(errno);
        let kept = |errno| BindError::EarlierKept {
            error: error(errno),
            state: state(),
        };
        let replaced = |errno| BindError::Step {
            step: "mappings",
            error: Some(error(errno)),
            state: state(),
        };
        let lock = |errno| BindError::Lock(error(errno));
        let (at_boot, by_hand) = (bind_request(&["--earlier-boot"]), bind_request(&[]));
        let status = |error, arguments: &Arguments| exit_status(&Err(error), arguments);
        for errno in [libc::ENOSPC, libc::EDQUOT, libc::EROFS] {
            assert_eq!(
                [
                    status(kept(errno), &at_boot),
                    status(lock(errno), &at_boot),
                    status(replaced(errno), &at_boot),
                    status(lock(errno), &by_hand),
                    status(replaced(errno), &by_hand),
                ],
                [AGAIN, AGAIN, STOP, STOP, STOP],
                "errno {errno}: at the unit's bind (the earlier boot's record kept, a lock, a record of this \
                 boot left), by hand (a lock, a record)"
            );
        }
        assert_eq!(
            [
                status(kept(libc::EIO), &at_boot),
                status(lock(libc::EIO), &at_boot)
            ],
            [STOP, STOP],
            "a failed write of another cause"
        );
        let retry = [
            "give the file system of that file room, or mount it for writing",
            "exit status 75 the unit kestrike-bind.service tries this command again",
        ];
        assert_slip(
            &bind_lines(&kept(libc::ENOSPC), &at_boot, None),
            "kestrike-bind: mappings failed: No space left on device (os error 28); device now \
             DeviceState { bdf: \"0000:00:1f.0\", driver: Some(\"nvme\"), driver_override: None }",
            &[
                "the record /run/kb/mappings was not written",
                "no storage space",
            ],
            &retry,
        );
        assert_slip(
            &bind_lines(&lock(libc::EROFS), &at_boot, None),
            "kestrike-bind: Lock(Os { code: 30, kind: ReadOnlyFilesystem, message: \"Read-only file \
             system\" }): Read-only file system (os error 30)",
            &["the lock file /run/kb/bind.lock", "read-only filesystem"],
            &retry,
        );
        for (refusal, arguments) in [
            (replaced(libc::ENOSPC), &at_boot),
            (kept(libc::EIO), &at_boot),
            (lock(libc::EROFS), &by_hand),
        ] {
            let lines = bind_lines(&refusal, arguments, None);
            assert_eq!(
                lines.len(),
                1,
                "a refusal at status 1 names no retry: {lines:?}"
            );
        }
    }

    #[test]
    fn a_bind_that_a_held_lock_refuses_exits_at_the_status_of_again_and_a_changed_address_at_stop()
    {
        if let Ok(scenario) = std::env::var(REPORT_CHILD) {
            let error = match scenario.as_str() {
                "held" | "held release" => BindError::Lock(io::ErrorKind::WouldBlock.into()),
                _ => BindError::Changed,
            };
            a_panic_ends_the_child();
            let arguments = match scenario.as_str() {
                "held release" => request(&["--release", "--state-dir", STATE]),
                _ => bind_request(&[]),
            };
            std::process::exit(i32::from(reported(
                Err(error),
                [""; 0],
                vec![],
                &arguments,
                None,
                &EniClasses::default(),
            )));
        }
        let id = "tests::a_bind_that_a_held_lock_refuses_exits_at_the_status_of_again_and_a_changed_address_at_stop";
        let seen = ["held", "held release", "changed"].map(|scenario| {
            let (reader, writer) = pipe();
            let (status, _) = child(id, scenario, writer);
            let mut errors = String::new();
            std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut errors).unwrap();
            (status.code(), errors.lines().next().map(str::to_owned))
        });
        assert_eq!(
            seen,
            [
                (
                    Some(75),
                    Some("kestrike-bind: Lock(Kind(WouldBlock)): operation would block".to_owned())
                ),
                (
                    Some(1),
                    Some("kestrike-bind: Lock(Kind(WouldBlock)): operation would block".to_owned())
                ),
                (Some(1), Some("kestrike-bind: Changed".to_owned())),
            ],
            "(the exit status, the first line on standard error) of a bind's held lock, of a release's held lock \
             and of a changed address"
        );
    }

    fn soft_limit(resource: libc::__rlimit_resource_t, soft: libc::rlim_t) -> bool {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `limit` is a writable `rlimit` that `getrlimit` fills before `setrlimit` reads it; each call
        // reads or changes the calling process's own limit.
        unsafe {
            libc::getrlimit(resource, &raw mut limit) == 0 && {
                limit.rlim_cur = soft;
                libc::setrlimit(resource, &raw const limit) == 0
            }
        }
    }

    const REFUSED: &str = "kestrike-bind: owner lock: a kept entry\nkestrike-bind: owner lock: another kept entry\n\
                           kestrike-bind: the release refused\n";

    const NOT_RUN: i32 = 77;

    #[expect(
        clippy::disallowed_methods,
        reason = "the child's premise is a thread that the host refuses to start"
    )]
    fn refused_under_a_limit(scenario: &str) -> ! {
        use std::os::fd::AsFd as _;
        let premise = match scenario {
            "no descriptor" => {
                soft_limit(libc::RLIMIT_NOFILE, 3)
                    && std::io::stderr().as_fd().try_clone_to_owned().is_err()
            }
            _ => {
                soft_limit(libc::RLIMIT_NPROC, 0)
                    && std::thread::Builder::new().spawn(|| ()).is_err()
            }
        };
        if !premise {
            std::process::exit(NOT_RUN)
        }
        a_panic_ends_the_child();
        let long = "k".repeat(3 * page());
        let kept: Vec<&str> = match scenario {
            "no thread, long" => vec![&long],
            _ => KEPT.to_vec(),
        };
        let result: Result<String, &str> = match scenario {
            "no thread, one pipe" => Ok("released".to_owned()),
            _ => Err("the release refused"),
        };
        std::process::exit(i32::from(ended(result, kept, [""; 0], one_pipe)))
    }

    fn page() -> usize {
        // SAFETY: `sysconf` reads one configuration value of the system.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(size).expect("premise: a page size")
    }

    fn ran(status: Option<i32>, premise: &str) -> bool {
        if status != Some(NOT_RUN) {
            return true;
        }
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {premise}"
        );
        eprintln!("not run: {premise}");
        false
    }

    fn pseudoterminal() -> (std::fs::File, std::os::fd::OwnedFd) {
        use std::os::fd::{FromRawFd as _, OwnedFd};
        let mut name = [0 as libc::c_char; 64];
        // SAFETY: `ptsname_r` requires `name` to be writable for the supplied length. On success, `name` contains a
        // NUL-terminated path, and each descriptor that `posix_openpt` and `open` return is this case's own.
        let (master, terminal) = unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
            let ready = master >= 0
                && libc::grantpt(master) == 0
                && libc::unlockpt(master) == 0
                && libc::ptsname_r(master, name.as_mut_ptr(), name.len()) == 0
                && libc::fcntl(master, libc::F_SETFL, libc::O_NONBLOCK) == 0;
            assert!(ready, "premise: a pseudoterminal");
            let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
            let terminal = libc::open(name.as_ptr(), flags);
            assert!(terminal >= 0, "premise: the pseudoterminal's other end");
            (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(terminal))
        };
        (std::fs::File::from(master), terminal)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the case bounds its wait for the terminal's bytes with host time"
    )]
    fn shown_on(mut master: std::fs::File, expected: &str) -> String {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        loop {
            let mut part = [0; 4096];
            if let Ok(taken) = std::io::Read::read(&mut master, &mut part) {
                seen.extend_from_slice(&part[..taken]);
            }
            let text = String::from_utf8_lossy(&seen).replace("\r\n", "\n");
            if text == expected || Instant::now() >= deadline {
                return text;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_tool_that_can_start_no_helper_thread_writes_its_lines_itself_onto_each_kind_of_stream() {
        if let Ok(scenario) = std::env::var(REPORT_CHILD) {
            refused_under_a_limit(&scenario)
        }
        let id = "tests::a_tool_that_can_start_no_helper_thread_writes_its_lines_itself_onto_each_kind_of_stream";
        let dir = state_scratch("unhelped");
        let path = dir.join("stderr");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let (status, _) = child(id, "no thread", file);
        let on_file = (status.code(), std::fs::read_to_string(&path).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        let (reader, writer) = pipe();
        let (status, _) = child(id, "no thread", writer);
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut seen).unwrap();
        let on_pipe = (status.code(), seen);
        let (mut near, far) = std::os::unix::net::UnixStream::pair().unwrap();
        let (status, _) = child(id, "no thread", std::os::fd::OwnedFd::from(far));
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut near, &mut seen).unwrap();
        let on_socket = (status.code(), seen);
        let (master, terminal) = pseudoterminal();
        let (status, _) = child(id, "no thread", terminal);
        let on_terminal = (status.code(), shown_on(master, REFUSED));
        let (reader, writer) = pipe();
        let second = writer.try_clone().unwrap();
        let (status, _, child) = child_onto(id, "no thread, one pipe", writer, second);
        drop(child);
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut seen).unwrap();
        let on_one_pipe = (status.code(), seen);
        if !ran(
            on_file.0,
            "a soft limit of tasks under which no thread starts",
        ) {
            return;
        }
        let whole = (Some(1), REFUSED.to_owned());
        assert_eq!(
            [on_file, on_pipe, on_socket, on_terminal],
            [whole.clone(), whole.clone(), whole.clone(), whole],
            "(exit status, standard error) onto a regular file, a pipe, a socket and a pseudoterminal"
        );
        assert!(
            on_one_pipe.0 == Some(0) && on_one_pipe.1.ends_with(&format!("released\n{KEPT_LINES}")),
            "(exit status, the pipe that carries both streams): the verdict stands ahead of the kept \
             lines: {on_one_pipe:?}"
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "the child's premise is a thread that the host refuses to start"
    )]
    fn a_move_that_can_start_no_helper_thread_writes_its_last_line_alone() {
        if let Ok(state_dir) = std::env::var(REPORT_CHILD) {
            let premise = soft_limit(libc::RLIMIT_NPROC, 0)
                && std::thread::Builder::new().spawn(|| ()).is_err();
            if !premise {
                std::process::exit(NOT_RUN)
            }
            a_panic_ends_the_child();
            std::process::exit(i32::from(moved_kept(Path::new(&state_dir))))
        }
        let id = "tests::a_move_that_can_start_no_helper_thread_writes_its_last_line_alone";
        let dir = state_scratch("unhelped-move");
        // The case makes the lock's file and takes no lock. A child that a sibling case starts holds
        // every open file of this process until it executes, so a lock taken and dropped here could
        // stand on behind the drop, and the child's move takes this lock.
        std::os::unix::fs::OpenOptionsExt::mode(
            std::fs::OpenOptions::new().write(true).create_new(true),
            0o600,
        )
        .open(dir.join(LOCK_NAME))
        .expect("premise: the directory's lock file");
        std::fs::write(dir.join("mappings.tmp"), b"cut").unwrap();
        let (status, stdout) = child(
            id,
            dir.to_str().expect("premise: a scratch path of UTF-8"),
            std::process::Stdio::null(),
        );
        let names = (
            dir.join("mappings.tmp").exists(),
            dir.join("mappings.tmp.legacy").exists(),
        );
        std::fs::remove_dir_all(&dir).unwrap();
        if !ran(
            status.code(),
            "a soft limit of tasks under which no thread starts",
        ) {
            return;
        }
        let last = format!("move-kept: 1 moved; {dir:?} synced\n");
        let lines = (
            stdout.contains("moved the staging entry"),
            stdout.ends_with(&last),
        );
        assert_eq!(
            (status.code(), names, lines),
            (Some(0), (false, true), (false, true)),
            "(exit status, (the staging name, the legacy name), (a moved line, the last line)): {stdout:?}"
        );
    }

    #[test]
    fn a_line_longer_than_its_pipe_s_room_ends_the_calling_thread_s_write_inside_the_patience() {
        use std::os::fd::AsFd as _;
        if let Ok(scenario) = std::env::var(REPORT_CHILD) {
            refused_under_a_limit(&scenario)
        }
        let id = "tests::a_line_longer_than_its_pipe_s_room_ends_the_calling_thread_s_write_inside_the_patience";
        let (reader, sink) = full_pipe(true);
        let mut reader = std::fs::File::from(reader);
        let mut first = vec![0; page()];
        std::io::Read::read_exact(&mut reader, &mut first).unwrap();
        let roomy = room(sink.as_fd(), 0).ok();
        let (status, spent, child) =
            child_onto(id, "no thread, long", std::process::Stdio::null(), sink);
        drop(child);
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut reader, &mut seen).unwrap();
        if !ran(
            status.code(),
            "a soft limit of tasks under which no thread starts",
        ) {
            return;
        }
        let text = format!(
            "kestrike-bind: owner lock: {}\nkestrike-bind: the release refused\n",
            "k".repeat(3 * page())
        );
        let arrived = seen.trim_start_matches('x');
        assert_eq!(
            (
                roomy,
                status.code(),
                spent < std::time::Duration::from_secs(20),
                text.starts_with(arrived),
                !arrived.is_empty() && arrived.len() < text.len(),
            ),
            (Some(true), Some(1), true, true, true),
            "(premise: poll reports room on the pipe, the exit status, the tool ended inside twenty seconds, \
             what arrived opens the text, and it is a part of the text and no more): spent {spent:?}, \
             {} bytes arrived",
            arrived.len()
        );
    }

    #[test]
    fn a_tool_at_its_limit_of_descriptors_writes_its_lines_through_the_stream_s_own_descriptor() {
        if let Ok(scenario) = std::env::var(REPORT_CHILD) {
            refused_under_a_limit(&scenario)
        }
        let id = "tests::a_tool_at_its_limit_of_descriptors_writes_its_lines_through_the_stream_s_own_descriptor";
        let (reader, writer) = pipe();
        let (status, _) = child(id, "no descriptor", writer);
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(reader), &mut seen).unwrap();
        if !ran(
            status.code(),
            "a soft limit of three descriptors under which no duplicate opens",
        ) {
            return;
        }
        assert_eq!((status.code(), seen), (Some(1), REFUSED.to_owned()));
    }

    #[test]
    fn a_failed_poll_ends_the_wait_for_room_with_the_poll_s_own_error() {
        const ENDED_AT_THE_POLL: i32 = 42;
        if std::env::var_os(REPORT_CHILD).is_some() {
            let (reader, sink) = full_pipe(false);
            assert!(
                soft_limit(libc::RLIMIT_NOFILE, 0),
                "premise: the child lowers its soft limit of descriptors to zero, under which poll refuses one entry"
            );
            a_panic_ends_the_child();
            let ended = written(&sink, "x");
            drop(reader);
            std::process::exit(match ended {
                Err(error) if error.raw_os_error() == Some(libc::EINVAL) => ENDED_AT_THE_POLL,
                Err(_) => 3,
                Ok(()) => 4,
            });
        }
        let id = "tests::a_failed_poll_ends_the_wait_for_room_with_the_poll_s_own_error";
        let (status, _) = child(id, "poll", std::process::Stdio::null());
        assert_eq!(
            status.code(),
            Some(ENDED_AT_THE_POLL),
            "42: the poll's EINVAL; 3: another error, as the deadline's; 4: no error; 0: no case ran"
        );
    }

    #[test]
    fn a_poll_that_reports_an_error_event_and_no_room_is_an_error_of_the_wait() {
        use std::os::fd::AsFd as _;
        let (reader, sink) = full_pipe(false);
        let full = room(sink.as_fd(), 0).map_err(|error| error.to_string());
        drop(reader);
        let closed = room(sink.as_fd(), 10_000).map_err(|error| error.to_string());
        let (reader, writer) = pipe();
        let writer = std::fs::File::from(writer);
        let empty = room(writer.as_fd(), 0).map_err(|error| error.to_string());
        drop(reader);
        assert_eq!(
            (full, closed, empty),
            (
                Ok(false),
                Err(format!(
                    "poll reported the events {:#x} and no room for a write",
                    libc::POLLERR
                )),
                Ok(true)
            ),
            "(a full pipe with its reader open, the same pipe behind its reader's close, waited for through \
             ten seconds while a child that another case forked still holds the reader, an empty pipe)"
        );
    }
}
