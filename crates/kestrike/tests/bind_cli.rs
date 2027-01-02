//! `kestrike-bind` validates its arguments before any effect. These tests
//! spawn the built binary through `CARGO_BIN_EXE_kestrike-bind`.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kestrike::failover::rollout::Family;

#[path = "../src/scratch.rs"]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
mod local_fs;

#[path = "support/bus_fault.rs"]
mod bus_fault;

#[path = "support/file_size_limit.rs"]
mod file_size_limit;

#[path = "../src/storage/device/spdk/hardware_tests/cell/binding_tests/stand_in.rs"]
mod child_writer;

use file_size_limit::capped;

#[path = "support/version.rs"]
#[allow(
    dead_code,
    reason = "this target expects the lines of its own binary's formats alone"
)]
mod version;

#[path = "support/format_set_word.rs"]
mod format_set_word;

#[path = "support/format_set_refusal.rs"]
mod format_set_refusal;

fn scratch(name: &str) -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    scratch::own_dir(
        &scratch::temp_base(owner),
        &format!("bind-cli-{name}"),
        0o700,
    )
}

fn command(args: &[&OsStr]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-bind"));
    command.env_clear().args(args);
    command
}

fn bind(args: &[&OsStr]) -> Output {
    command(args).output().unwrap()
}

fn first_difference(printed: &[u8], file: &[u8]) -> Option<usize> {
    (printed.iter().zip(file))
        .position(|(a, b)| a != b)
        .or_else(|| (printed.len() != file.len()).then(|| printed.len().min(file.len())))
}

/// After `--state-dir <dir>`, `--help` and `-h` take effect at once or
/// after `--release` or `--wc-manifest m --volume vol-0`: each prints the
/// help file on standard output with its four manifest line forms, exits 0
/// unprivileged and leaves the state directory absent. `--help` as the value
/// of `--wc-manifest` is a path, which reaches the privilege check.
#[test]
fn help_prints_the_help_file_and_exits_zero_before_any_effect() {
    let dir = scratch("help");
    let state = dir.join("state");
    let run = |args: &[&OsStr]| command(args).current_dir(&dir).output().unwrap();
    let text = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/help/kestrike-bind.md"
    ))
    .unwrap();
    let forms = [
        "kernel=<release>\n",
        "config_sha256=<hex>\n",
        "patch=<text>\n",
        "module=<name>:<file>:<sha256>:<srcversion>\n",
    ];
    let synopsis = [
        "kestrike-bind --wc-manifest <file> <devices>",
        "[--allow-no-iommu] [--earlier-boot] [--owner-file <file>]",
        "kestrike-bind --release [--volume vol-0123456789abcdef0 [--detached] | --record <identity>]",
        "kestrike-bind --move-kept --state-dir <dir>\n",
        "moved the staging entry \"<name>\" to \"<new name>\" in \"<directory>\": <type>, user <uid>, names <count>, bytes <size>, device <number>, inode <number>, sha256 <hex>\n",
        "kestrike-bind --help\n",
        "kestrike-bind --version\n",
        "<devices> is <volume>, <eni>, or <volume> <eni>:\n",
        "--volume vol-0123456789abcdef0 [--kind <ebs|nvme|hdd>] [--serial <text>]",
        "--eni eni-0123456789abcdef0 --peer <ipv4> [--peer <ipv4>]...",
        "identity: unverifiable what=<label>",
        "identity: unverifiable what=canary",
    ];
    let rules = [
        "`--state-dir` names the state directory, `/run/kestrike` where the option is absent, which the tool creates with mode 0700 where it is missing. For a volume that a `kestrike-soak` run follows, `--state-dir` names a directory of mode 0700 that belongs to the user that runs the soak, under ancestors that only root or that user can write, outside `/run` and `/var/run`: a reboot empties those two, and the soak refuses a state directory under them. The bind admits a directory that root owns and alone can write, so one directory passes both where the soak runs as root. The default `/run/kestrike` serves a bind that no soak follows.",
        "A bind records `patch` in the mappings file as `wc.patch`, the dataplane's startup report carries it on its `wc` line, and the deployment that approves the modules names it; the host checks read `kernel`, `config_sha256` and the `module=` lines, and a manifest that differs in `patch` alone gets the same answer from each of them.",
        "The tool gives `patch` no meaning: it takes any text of that form and compares it with nothing on the host, so a deployment whose kernel carries no patch revision still writes the line, with a label of its own.",
        "among the controllers on the kernel's `nvme` driver, and refuses with `identity: not-found` where none of them reports it, as where the volume is not attached, where the serial looked up is another than the one its controller reports, or where its controller is bound to another driver, as a bind under another state directory leaves it on `vfio-pci`.",
        "a record of a format this build does not read (`Mappings(Version)`, and `Mappings(OtherVersion { record: <n>, build: <m> })` where the record's one `format` line names the format `<n>` and this build writes the format `<m>`), at a release, at a bind with `--earlier-boot` and, for the record of an `--other-state-dir`, at every bind; a record of another instance or of another boot at a release and at a bind with `--earlier-boot` (`Mappings(Instance)`, `Mappings(Boot)`); `EarlierRecord(..)`;",
        "A state directory on a file system that a reboot clears, as a tmpfs is, loses its record with the reboot. A state directory on persistent storage keeps the record through a reboot: the record then names a bind of an earlier boot, and a bind without `--earlier-boot` in that directory refuses with `AlreadyBound`.",
        "A release of a state directory whose record names a bind of an earlier boot clears the record. Where the record names this instance and a boot ID of the kernel's form other than this boot's, and each device it names stands at its recorded address with PCI IDs the record admits, on its kernel driver, `nvme` for a controller and `ena` for an ENI, which the record names as its original driver, the release removes the record and moves no device: it writes no driver, no override and no network state, leaves the directory's `bind.lock` and `soak-store` in place, prints `cleared the record of the earlier boot <boot>` on standard output and exits 0.",
        "Make a release or a bind only where no hosted client ran on this boot of the host, whatever state directory it used and also where it has exited, as the Entry conditions of RB-bind-volume state. The rule is the operator's to hold: the tool reads no hosted client's history. Where one ran, or where that cannot be shown, release and bind nothing, start nothing on the host, leave a client that runs running and the record in place, and escalate to the owner of the host's bindings.",
        "The network configuration is the ENI's MTU, its link state, its addresses in listed order and its routes in any order: a release assigns the addresses in the recorded order, and the kernel takes each prefix's primary and a route's source from that order. So an address that changes its place among the ENI's addresses between the two checks, with every address and route kept, refuses the bind with `Changed` and no driver write for the ENI. A bind that names a volume as well has moved the controller by then and returns it to `nvme`, and answers `Unrestored` with the record kept where that return fails, as stated above for the route-step lock. Such a change of place costs one refused bind and one more run of the same command, which reads the new order in both checks unless the refused bind's record stayed; under RB-bind-volume, follow its step 3, which escalates that line.",
        "The release takes the state directory's lock, whose taking removes a whole or empty staging file of the directory's records as for every bind and every release that takes the lock, and the lock of each recorded device, and holds each to the record of each `--other-state-dir` as the item on `OtherOwner` states: on a host with other owners, give it each of their directories that stands on the host now.",
        "A release decides by the record it reads under the state directory's lock: where a bind of this boot has put its record there since the read that showed the record of the earlier boot, the same command restores that record's devices and prints `released`. So keep every other bind, release and client start off the directory from that read until the release has returned.",
        "The state directory's lock refuses ahead of every condition, and a device's lock and another owner's record ahead of the conditions of the devices, each with its own line and with the record kept.",
        "Where the release reaches a condition of the boot ID or of a device and that condition fails, it keeps the record byte for byte and refuses with `Mappings(Boot)`, before any driver write: a boot ID of another form, in the record or as the host reads its own, a record that names another original driver, or a recorded device that is absent, holds other PCI IDs, sits on another driver or on none, as one bound to `vfio-pci` again does, or whose driver link could not be read. For a device, the cause line names it with the PCI IDs and the driver the release read and the original driver the record names.",
        "a release that restores devices applies the running binary's kernel and VFIO checks to the running host against the manifest the mappings file records, and refuses a binding those checks reject with `Wc` before any driver write, keeping the mappings file. A release that clears the record of an earlier boot writes no driver file and runs none of those checks, so it clears under another kernel or other VFIO modules than the record's manifest names.",
        "a bind and a release that restores devices refuse another configuration with `Wc(Interface(\"<symbol>\"))`, and a release that clears the record of an earlier boot reads no configuration.",
        "`AlreadyBound: a mappings record exists in \"<state-dir>\"; the requested bind of volume \"<volume>\" was not performed`",
        "`Request`: an ENI bind names more than 65,535 peers, or a peer that names no single station, as stated above for `--peer`. The cause names the count where the peers number more than 65,535, and otherwise each such peer once, in the order of its first place in the command, at most eight of them with the count of the rest.",
        "An ENI bind takes 1 to 65,535 `--peer` options, repeats included, and the bind refuses more with `Request`. It refuses with `Request` as well a `--peer` that names no single station: the unspecified address `0.0.0.0`, a loopback address (127.0.0.0/8), a multicast address (224.0.0.0/4) or the limited broadcast address `255.255.255.255`. Either refusal stands ahead of the bind's checks of its devices: the bind then publishes no record, writes no driver file, changes no neighbor entry and moves no device. A peer of none of these classes may lie outside the ENI's subnet: the bind admits it, with the subnet's router as its next hop.",
        "of `override`, `unbind`, `bind`, `restore`, `mappings` and `network`",
        "`namespace`, `nsid`, `queue/logical_block_size`, `serial` or `size`, or its PCI function's `driver_override`, is missing or malformed.",
        "the metadata's `mac`, `device-number`, `network-card`, `local-ipv4s` or `subnet-ipv4-cidr-block`, or the device's `addr_assign_type`, `device` or `driver_override`, is missing or malformed.",
        "`local-ipv4s` also stands for a metadata address that is not the interface's one address inside its subnet or that the device does not carry, and for one inside its subnet that names no single station: the unspecified address `0.0.0.0`, a loopback address (127.0.0.0/8), a multicast address (224.0.0.0/4) or the limited broadcast address `255.255.255.255`. `addr_assign_type` also stands for a MAC that is not the device's permanent one.",
        "`Format` also stands for a well-formed value that the read refuses, and names its field: `eni.ipv4` for an ENI address outside the subnet that `eni.cidr` records, for one that names no single station, as `local-ipv4s` states above, and for one that the saved addresses of `eni.addresses` lack; `eni.mac` for a MAC that is all zeros or a group address, the broadcast address among them; and `eni.next_hops` for a next hop under such a MAC and for a second MAC under one hop address, which is a peer's own address inside the ENI's subnet and the subnet's router for every peer outside it; and `eni.bdf` for an ENI at the PCI address of the record's controller. So the tool can refuse a record of its own `format` that an earlier build admitted, as the paragraph on installing another build states below.",
        "A bare kind or operating system error names none on the first line: `Lock(Kind(PermissionDenied))` stands, among others, for a device lock directory that its group or other users can reach.",
        "A remedy that gives a release command names `--other-state-dir` for each other owner's state directory beside the binding's own `--state-dir`",
        "a manifest that is absent, a symbolic link or behind more links than the kernel follows, a directory, a FIFO, a socket or a device, below an entry that is no directory or named with a trailing separator, opened with a device, an inode or a mount ID that the tool could not read, denied permission at its open, file system type read, `fstat` or read,",
        "`write-combining manifest <file>: Manifest(\"<what>\")`: the manifest could not be opened or read (`file`), stands on a file system type outside the list above (`file system`), grants its group or other users write permission (`mode`), has another owner than root (`owner`), holds a line with no `=` (`line`) or a key other than the four (`key`), holds a `kernel`, `config_sha256` or `patch` line that is absent, repeated, empty or holds a `=`, or holds a `module=` line the parser refuses (`module`).",
        "RB-bind-volume step 3 routes the line of a kept entry, which names the step unless its cause is that the mount of the entry or of its directory could not be read: that line ends at its cause. The line of a failed sweep names no entry and no step.",
        "Behind a bind or a release that took the state directory's lock, the tool prints `owner lock: <report>` on standard error",
        "once for each staging entry the lock removed, as `removed the staging entry \"<name>\" in <state-dir>: a file of user <uid> with one name, empty`, or with `<n> bytes that its record's proof accepts` in the place of `empty`,",
        "The line of a removed entry reports a removal that is made and names no step.",
        "The lines stand ahead of a refusal's line and also beside a `bound` or `released` line or the line of a release that skipped a controller that left or cleared the record of an earlier boot, and the exit status is the bind's or the release's with them or without.",
        "while another error of its open, file system type read, `fstat` or read prints the failed call and its error as the cause and a manifest on a file system type outside the list prints `Manifest(\"file system\")` alone",
        "A `patch` that ends in a carriage return, which a last line with no line feed behind it can hold, passes the parser and fails the bind at its `mappings` step, before any driver write: the record would not read back as written.",
        "For the state directory, and for every entry on the way to it, the kernel must report a local file system type: tmpfs, ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs.",
        "The manifest must be a regular file on one of those file system types: the tool refuses with `Manifest(\"file system\")` a manifest on another type, and with `Manifest(\"file\")` a path that names a symbolic link, a FIFO, a socket, a directory or a device, a manifest whose open, file system type read, `fstat` or read fails, and one that holds more than 1,048,576 bytes.",
        "The state directory's file system must take an unnamed file (`O_TMPFILE`): a bind stages its mappings record in one, and refuses at its `mappings` step, before any driver write, where the file system refuses that open.",
        "A volume owner gives `--state-dir` a 0700 directory outside `/run` and `/var/run`, on ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs: the owner's attach of the volume refuses a state directory on tmpfs and one in `/run` or `/var/run`, the default `/run/kestrike` among them, so a bind there moves the device and the attach then refuses.",
        "`--kind` and `--serial` each need `--volume`.",
        "A bind refuses a route whose destination holds a bit below its prefix length, one whose prefix length, `metric`, numeric `scope`, `realm`, side of `realms` or numeric metric stands in another form than decimal digits with no leading zero, one at scope `nowhere` or 255, one whose `realm` is above 65535, and one whose `hoplimit` is above 255, `mtu` above 65520 or `advmss` above 65495: a release would write another route for it, or none.",
        "`scope` as `host`, `link`, `global`, `site` or a number below 255, `src`, `metric`, `tos`, `onlink`, a numeric `realm` of at most 65535, a numeric `realms` pair with each side at most 255,",
        "a route with `onlink` needs neither, and its IPv4 gateway must be no address of the ENI, no broadcast address of one, and no address whose entry of the local table in the capture's route listing, under the longest prefix that holds it, is a `local`, `broadcast`, `anycast` or `multicast` entry of another interface, an entry of those four types that lists no table counted with that table's, each of which the kernel refuses at the release; an address that another interface takes behind the capture refuses the release's replay all the same;",
        "The capture holds an IPv6 gateway against no address of the host: the kernel refuses, with `Gateway can not be a local address.`, a link-local gateway that is the ENI's own address and any other gateway that an interface of the host holds as its own, and a release whose replay meets that keeps the record and leaves the ENI on its kernel driver without that route and each route that the replay orders behind it.",
        "On a link that is up, an IPv4 address of the ENI that is the broadcast address of another of its addresses, that address's `brd` or the last address of its prefix, refuses the bind with `broadcast`.",
        "The refusal comes at the bind's first check, ahead of the record and of every driver write, and the cause names `ip -4 addr show dev <device>`.",
        "Where the address arrives between the bind's two checks, the second check refuses the same way, with no driver write for the ENI, and a bind that names a volume as well returns its controller as stated for `Changed` below.",
        "To bind such an ENI, the owner of its addresses takes off the interface the address whose `brd`, or whose prefix's last address, is the other address, and assigns it again with the `brd` and the prefix length it is meant to have; under RB-bind-volume the line goes to step 3's item on `Eni(Unverifiable(\"<what>\"))` with any other word, which sets no address and escalates.",
        "The removal of an address can remove the other addresses of its prefix and the routes through it, and an address that stood under a broadcast entry has no route of its prefix, so the owner compares the interface's addresses and routes with those it is meant to have ahead of the bind.",
        "A bind refuses an ENI that is a port of a bond, bridge or VRF with `master`, and one that another device is stacked on with `upper`.",
        "A read of routes or of rules is made as several runs of `ip`: each of the three programs of a bind's capture that list routes and rules and a release's route read runs `ip` again on the same commands",
        "An IPv4 address of the ENI refuses the bind with `label` under a label other than the ENI's name, as `ens6:1` is, with `scope` at a scope other than `global` or inside 127.0.0.0/8, with `peer` where it names a peer, with `deprecated` where it is deprecated, and with `addresses` where its object in the address listing holds a member outside those named above, as `tentative` or `protocol`, or one of them in another type or range, as a prefix length above 32; an IPv6 address of the ENI other than one link-local address refuses it with `ipv6`.",
        "the release holds the device at that index to the recorded MAC",
        "or the device's `link_type` and `address` are not `ether` and the recorded MAC",
        "A loaded module other than those three, `vfio_iommu_type1` for one, needs no line. At a bind each listed module's file must hash to its line's digest and declare its line's `srcversion`: once the kernel, interface and loaded checks pass, a bind refuses with `Wc(Module(\"<name>\"))` the first listed module, in the manifest's order, whose file cannot be read or does not.",
        "Where standard output loses the `bound` line, the state directory's mappings file holds the mappings that line prints: the bind writes it before its first driver write and keeps it once the bind completes.",
        "`--version` or `-V`, at any place on the command line, a value's place included, answers ahead of `--help` and of every other argument and check.",
        "`the version text: <error>`: standard output refused the answer to `--version` or `-V`; exit 1.",
        "`this build recorded no source revision: its build command gave no KESTRIKE_SOURCE_REVISION`: the answer to `--version` or `-V` of a build that recorded none, behind the answer's lines on standard output; exit 1.",
        "A bind run under a file size limit below its mappings record's size, with `SIGXFSZ` at its default action and unblocked on the thread that runs the bind, ends by that signal at its `mappings` step, before any driver write, and leaves no `mappings.tmp` in the state directory: the record's bytes go to a file with no name, which takes that name only once they are whole and synced; with the signal blocked or ignored, the write fails and the bind exits 1 at that step.",
        "The act is the escalation, which RB-bind-volume step 3 states for a bind of an `ebs` volume: a bind takes the ENI only while no class holds an entry. A network service that configures every `ena` device, as `amazon-ec2-net-utils` does on Amazon Linux 2023, writes such entries and writes them again when the ENI returns to `ena` at a release, until the deployment takes the ENI out of that service, as RB-bind-volume states.",
        "A remedy names no removal of a record by hand, of a route or of a rule, and no change of an entry another user could have written",
        "`--move-kept --state-dir <dir>` moves each entry at a staging name of the state directory, and of its `soak-store`, to a name that ends in `.legacy` in the same directory. It binds and releases nothing, reads no device and no driver file, writes no record and keeps every entry in its directory.",
        "Where a bind, a release, a client, a soak or an owner holds the lock, the run refuses with `Lock(Kind(WouldBlock))`, as a second bind does, and moves nothing.",
        "It holds its locks until its last sync has returned, so no process that takes the lock runs between the run's first read of the directory and that sync.",
        "Exit 0, with the last line `move-kept: <count> moved; \"<dir>\" synced` on standard output: every entry at a staging name is moved aside, a whole staged `watermark` apart, and each directory is synced.",
        "Exit 1, with the last line `move-kept: refused, nothing moved` on standard error: the run renamed nothing.",
        "Exit 3, with the last line `move-kept: stopped after <count> renames with its directory syncs incomplete` on standard error: the run renamed that many entries and did not reach the end of its syncs.",
        "Each of them goes to escalation: a later run that ends at exit 0 moves what still stands at a staging name and shows nothing of the renames this run made.",
        "The lock excludes a process that takes it on the same `bind.lock`: nothing may remove or replace `bind.lock` or the state directory while the run lasts.",
        "The receipt check refuses a `KESTRIKE_SOAK_RECEIPT` whose last name is a `.legacy` name that the move gives a staging entry of these directories, or that is another name of the file under such a name, as it refuses a staging name and ahead of the write that empties a receipt.",
        "A run refuses over a symbolic link of these two directories that leads to an entry it would move, as the lines of exit 1 state, since the receipt check refuses over a link it follows to no target; a link elsewhere than in the two directories is outside that read and dangles behind the move.",
        "The record is the bind's one licence: the bind runs only where the record names this instance, a boot ID other than this boot's, and the devices of the command, which are the volume under its `--kind`, with the serial the bind looks up, which is the `--serial` or, where the command gives none, the volume ID's `vol` form, and the ENI, each by its ID, with no volume and no ENI on one side alone.",
        "Ahead of every lock of a device and with the record kept, it refuses with `Mappings(Io(..))` of kind `NotFound` where the directory holds no record, as ahead of a first bind and behind a release, with `EarlierRecord(ThisBoot)` where the record holds this boot's ID, and with `EarlierRecord(Devices)` where the record names other devices.",
        "The record of the earlier boot stands until the bind's own record takes its name at the bind's `mappings` step, ahead of the first driver write, so a bind that refuses ahead of that step leaves it byte for byte.",
        "Each record write of a bind with the option replaces the entry at the record's name by one rename, under the state directory's lock, so the directory holds a record at every moment of the run.",
        "A bind that refuses behind that step with its devices on their kernel drivers, and a bind whose `mappings` step fails, writes in the place of its own record a record of the earlier boot's ID that names the devices this run resolved, at the addresses whose locks the run holds, so the next run with the option binds over it.",
        "Where that write failed ahead of its rename, the record that stood at the record's name ahead of it stands. That is the bind's own record, of this boot and over devices on their kernel drivers, where the `mappings` step had put it there, and each later run of this boot with the option refuses with `EarlierRecord(ThisBoot)`. It is the record of the earlier boot where the `mappings` step had failed ahead of its own rename, and the next run with the option binds over it.",
        "One command line takes neither answer: where the first word is `--earlier-boot`, each of `--help`, `-h`, `--version` and `-V`, at any place, exits 2 with the usage line and no answer.",
        "The same holds behind a power cut on XFS and on ext4 with its journal and its write barriers, where a rename replaces an entry whole; on another file system the tool states nothing for a power cut.",
        "The cases behind these sentences end a run by an unwind in the test's process on a running host, and no run cut a host's power.",
        "A bind that completes prints `cleared the record of the earlier boot <boot>` and then its `bound` line on standard output.",
        "Behind its checks of the record's instance and boot and ahead of every device lock, the release compares that ID, in its `vol-` form, with the volume the record names.",
        "Where the record names another volume, or none, as the record of an ENI alone does, the release refuses with `OtherVolume { expected: .., recorded: .. }`, which prints the expected ID in the `vol-` form and the recorded volume as the record holds it, or `None`, keeps the record byte for byte, takes no device lock, reads no record of an `--other-state-dir`, writes no driver file and runs no command.",
        "In every other case, as where the function of the record's mark stands at the address, or any function under a record of format 4, the release refuses with `NotRecorded(<device>)` ahead of every VFIO group guard, driver write and command and keeps the record: a controller that stands at the address behind the detach, as one of another volume does, keeps its driver and its override, on `nvme`, on `vfio-pci` or on no driver.",
        "A release with `--detached` prints `released` in no case.",
        "A bind that `Lock(Kind(WouldBlock))` or `Lock(Custom { kind: WouldBlock, error: DirectoryLockRefusal })` refuses, where another holder has a lock the tool takes,",
        "`Lock(Custom { kind: WouldBlock, error: DirectoryLockRefusal })` stands for another holder of the lock that a bind, a release and a client place on the state directory itself behind the file's, with exit 75 at a bind and exit 1 at a release.",
        "`Network(<device>)`: at a release, no single network device with the recorded MAC was found on the recorded ENI. The release answers it at one of two places, and the line does not say which. Ahead of every VFIO group guard and driver write, for an ENI that already stands on its recorded driver: the release then wrote no driver file and ran no network command that writes. Or behind the release's driver restores, at the restore of the ENI's network state: the restores made until then stand, and the ENI's network state is not restored in full. The record stays in both cases.",
        "`--detached` stands beside `--release` and `--volume` alone: a release with no `--volume`, a bind and a `--move-kept` that name it exit 2 with `choose one action`.",
    ];
    let state_dir: [&OsStr; 2] = ["--state-dir".as_ref(), state.as_os_str()];
    for help in ["--help", "-h"] {
        for (ahead, behind) in [
            (&[][..], &[][..]),
            (&["--release"], &[]),
            (&["--wc-manifest", "m", "--volume", "vol-0"], &[]),
            (&["--release", "--volume", "vol-0"], &[]),
            (&[], &["--bogus"]),
        ] {
            let mut args: Vec<&OsStr> = state_dir.to_vec();
            args.extend(ahead.iter().map(OsStr::new));
            args.push(help.as_ref());
            args.extend(behind.iter().map(OsStr::new));
            let output = run(&args);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(0), "{args:?}: {stderr}");
            assert_eq!(
                first_difference(&output.stdout, &text),
                None,
                "{args:?}: {} bytes printed, {} in the file",
                output.stdout.len(),
                text.len()
            );
            assert!(output.stderr.is_empty(), "{args:?}: {stderr}");
            let stdout = String::from_utf8_lossy(&output.stdout);
            for fragment in forms.iter().chain(&synopsis) {
                assert!(stdout.contains(fragment), "{args:?}: {fragment}");
            }
            let prose = stdout.split_whitespace().collect::<Vec<_>>().join(" ");
            for rule in rules {
                assert!(prose.contains(rule), "{args:?}: {rule}");
            }
            let barred =
                prose.find("Make a release or a bind only where no hosted client ran on this boot");
            assert!(
                barred.is_some()
                    && barred < prose.find("A release of a state directory whose record names a bind of an earlier boot clears the record."),
                "{args:?}: the rule on a hosted client stands ahead of the release of an earlier boot's record"
            );
            assert!(!stdout.contains("Identity(Unverifiable"), "{args:?}");
            assert!(
                !prose.contains("Remove those routes and rules before binding"),
                "{args:?}"
            );
            assert_eq!(
                stdout.matches("[--other-state-dir <dir>]...").count(),
                2,
                "{args:?}"
            );
            assert!(!stdout.contains("<dir>...]"), "{args:?}");
            assert!(!state.exists(), "{args:?} created the state directory");
        }
        let bare = run(&[help.as_ref()]);
        assert_eq!(bare.status.code(), Some(0), "{help}");
        assert_eq!(first_difference(&bare.stdout, &text), None, "{help}");
        assert!(bare.stderr.is_empty(), "{help}");
        let refused = run(&[
            state_dir[0],
            state_dir[1],
            "--bogus".as_ref(),
            help.as_ref(),
        ]);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert_eq!(refused.status.code(), Some(2), "{help}: {stderr}");
        assert!(refused.stdout.is_empty(), "{help}");
        assert!(
            stderr.starts_with("kestrike-bind: unknown argument --bogus; give --wc-manifest"),
            "{help}: {stderr}"
        );
        assert_usage_lines(&stderr);
        assert!(!state.exists(), "{help} created the state directory");
    }
    let serial = run(&[
        state_dir[0],
        state_dir[1],
        "--release".as_ref(),
        "--serial".as_ref(),
        "--help".as_ref(),
    ]);
    let stderr = String::from_utf8_lossy(&serial.stderr);
    assert_eq!(serial.status.code(), Some(2), "{stderr}");
    assert!(serial.stdout.is_empty());
    assert!(
        stderr.starts_with("kestrike-bind: choose one action; give --wc-manifest"),
        "{stderr}"
    );
    assert_usage_lines(&stderr);
    let valued = run(&[
        state_dir[0],
        state_dir[1],
        "--wc-manifest".as_ref(),
        "--help".as_ref(),
        "--volume".as_ref(),
        "vol-0123456789abcdef0".as_ref(),
    ]);
    assert_eq!(valued.status.code(), Some(1));
    assert!(valued.stdout.is_empty());
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    if unsafe { libc::geteuid() } != 0 {
        let stderr = String::from_utf8_lossy(&valued.stderr);
        assert_eq!(stderr, "kestrike-bind: must run as root\n");
        assert!(!state.exists());
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn version_answers_with_the_build_s_revision_and_the_mappings_format_ahead_of_every_argument() {
    let dir = scratch("version");
    let state = dir.join("state");
    let run = |args: &[&OsStr]| command(args).current_dir(&dir).output().unwrap();
    let formats = [version::both(Family::Mappings)];
    let state_dir: [&OsStr; 2] = ["--state-dir".as_ref(), state.as_os_str()];
    for asked in ["--version", "-V"] {
        for (ahead, behind) in [
            (&[][..], &[][..]),
            (&["--release"], &[]),
            (&["--wc-manifest"], &["--volume", "vol-0"]),
            (&["--bogus"], &[]),
            (&["--help"], &[]),
            (&[], &["--help"]),
            (
                &["--release", "--volume", "vol-0", "--serial"],
                &["version"],
            ),
        ] {
            let mut args: Vec<&OsStr> = state_dir.to_vec();
            args.extend(ahead.iter().map(OsStr::new));
            args.push(asked.as_ref());
            args.extend(behind.iter().map(OsStr::new));
            version::assert_answer("kestrike-bind", &formats, &run(&args), &args);
            assert!(!state.exists(), "{args:?} created the state directory");
        }
        version::assert_answer("kestrike-bind", &formats, &run(&[asked.as_ref()]), &asked);
        let behind_the_word: [&OsStr; 2] = ["format-set".as_ref(), asked.as_ref()];
        version::assert_answer(
            "kestrike-bind",
            &formats,
            &run(&behind_the_word),
            &behind_the_word,
        );
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let refused = command(&[asked.as_ref()]).stdout(full).output().unwrap();
        assert_eq!(refused.status.code(), Some(1), "{asked}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.starts_with("kestrike-bind: the version text: "),
            "{asked}: {stderr}"
        );
        assert_eq!(stderr.lines().count(), 1, "{asked}: {stderr}");
    }
    for word in ["version", "--Version", "-v", "--version=1"] {
        let refused = run(&[state_dir[0], state_dir[1], word.as_ref()]);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert_eq!(refused.status.code(), Some(2), "{word}: {stderr}");
        assert!(refused.stdout.is_empty(), "{word}");
        assert!(
            stderr.starts_with(&format!(
                "kestrike-bind: unknown argument {word}; give --wc-manifest"
            )),
            "{word}: {stderr}"
        );
        assert!(!state.exists(), "{word} created the state directory");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The version case passes in this test binary in a shell that names one revision, in one that names another,
/// in one that names the empty text and in one that names none. At least two of the four differ from what the
/// build was given. Rejects an expected revision read from the environment in which the test runs and, in a
/// build that was given a revision, a helper that takes the shell's empty text for none.
#[test]
fn the_version_case_expects_its_build_s_revision_in_a_shell_that_names_another_or_none() {
    const CASE: &str =
        "version_answers_with_the_build_s_revision_and_the_mappings_format_ahead_of_every_argument";
    let again = std::env::current_exe().unwrap();
    let (one, another) = ("1".repeat(40), "2".repeat(40));
    for named in [Some(one), Some(another), Some(String::new()), None] {
        let mut case = Command::new(&again);
        case.args(["--exact", CASE]);
        match &named {
            Some(revision) => case.env(kestrike::version::VARIABLE, revision),
            None => case.env_remove(kestrike::version::VARIABLE),
        };
        let output = case.output().unwrap();
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && printed.contains("test result: ok. 1 passed"),
            "in a shell that names {named:?}: {printed}"
        );
    }
}

/// The build command that `help/kestrike-bind.md` states, and a scratch directory in which a stand-in for
/// Cargo writes down the revision that the command gives it.
struct BuildCommand {
    dir: PathBuf,
    text: String,
    given: PathBuf,
    path: OsString,
}

/// The search path `path` with `dir` ahead of its entries.
fn led_by(dir: &Path, path: &OsStr) -> OsString {
    let entries = std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(path));
    std::env::join_paths(entries).unwrap()
}

impl BuildCommand {
    fn new(name: &str) -> Self {
        let dir = scratch(name);
        let help = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/help/kestrike-bind.md"
        ))
        .unwrap();
        let command = help.split_once("```sh\n").unwrap().1;
        let command = command.split_once("```").unwrap().0;
        assert!(
            command.ends_with(
                "\nKESTRIKE_SOURCE_REVISION=\"$revision\" cargo build --locked --release -p kestrike --bin kestrike-bind\n"
            ),
            "{command}"
        );
        let bin = dir.join("bin");
        fs::create_dir(&bin).unwrap();
        let stand_in = "#!/bin/sh\nprintf '%s' \"$KESTRIKE_SOURCE_REVISION\" > \"$GIVEN\"\n";
        child_writer::written_by_a_child(&bin.join("cargo"), stand_in, Command::output);
        Self {
            text: command.to_owned(),
            given: dir.join("given"),
            path: led_by(&bin, &std::env::var_os("PATH").unwrap()),
            dir,
        }
    }

    fn tool(&self, path: &OsStr, program: &str, args: &[&str], at: &Path) -> Output {
        Command::new(program)
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIVEN", &self.given)
            .args(args)
            .current_dir(at)
            .output()
            .unwrap()
    }

    fn git(&self, args: &[&str], at: &Path) -> String {
        let output = self.tool(&self.path, "git", args, at);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "git {args:?}: {stderr}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    /// A repository in the scratch directory whose one commit holds the file `tracked`.
    fn repository(&self) -> PathBuf {
        let repo = self.dir.join("repo");
        fs::create_dir(&repo).unwrap();
        self.git(&["init", "-q"], &repo);
        self.git(&["config", "user.name", "case"], &repo);
        self.git(&["config", "user.email", "case@example.invalid"], &repo);
        fs::write(repo.join("tracked"), "a\n").unwrap();
        self.git(&["add", "tracked"], &repo);
        let message = "The case's one tracked file.";
        self.git(&["commit", "-q", "-m", message], &repo);
        repo
    }

    /// The exit status of `sh <mode>` over the command in `at`, and what the stand-in wrote down.
    fn ended(&self, path: &OsStr, mode: &str, at: &Path) -> (Option<i32>, Option<String>) {
        let _ = fs::remove_file(&self.given);
        let output = self.tool(path, "sh", &[mode, &self.text], at);
        (output.status.code(), fs::read_to_string(&self.given).ok())
    }
}

#[test]
fn the_help_s_build_command_gives_the_build_the_revision_of_the_checkout_s_own_repository_alone() {
    let command = BuildCommand::new("build-command");
    let dir = &command.dir;
    let git = |args: &[&str], at: &Path| command.git(args, at);
    let built = |at: &Path| {
        let [plain, errexit] = ["-c", "-ec"].map(|mode| command.ended(&command.path, mode, at));
        assert_eq!(
            plain,
            errexit,
            "{}: `sh -c` and `sh -ec` end alike",
            at.display()
        );
        plain
    };
    let with = |revision: &str| (Some(0), Some(revision.to_owned()));
    let (repo, linked) = (dir.join("repo"), dir.join("linked"));
    fs::create_dir(&repo).unwrap();
    git(&["init", "-q"], &repo);
    fs::write(repo.join("tracked"), "a\n").unwrap();
    git(&["add", "tracked"], &repo);
    let author = [
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
    ];
    let commit = ["commit", "-q", "-m", "The case's one tracked file."];
    git(&[&author[..], &commit[..]].concat(), &repo);
    let head = git(&["rev-parse", "HEAD"], &repo);
    assert!(kestrike::version::is_revision(&head), "{head}");
    assert_eq!(built(&repo), with(&head), "a clean checkout");
    let index = fs::read(repo.join(".git/index")).unwrap();
    let tracked = fs::File::options().write(true).open(repo.join("tracked"));
    (tracked.unwrap().set_modified(std::time::UNIX_EPOCH)).unwrap();
    assert_eq!(
        built(&repo),
        with(&head),
        "a tracked file of another time with the commit's bytes"
    );
    assert!(
        fs::read(repo.join(".git/index")).unwrap() == index,
        "the command leaves the index as it stands"
    );
    fs::write(repo.join("untracked"), "").unwrap();
    assert_eq!(built(&repo), with(&head), "an untracked file");
    git(&["worktree", "add", "-q", "--detach", "../linked"], &repo);
    assert_eq!(built(&linked), with(&head), "a linked worktree");
    let archive = repo.join("archive");
    fs::create_dir(&archive).unwrap();
    assert_eq!(
        git(&["rev-parse", "HEAD"], &archive),
        head,
        "a read that searches upward finds the repository around the archive"
    );
    assert_eq!(built(&archive), with(""), "an archive in a work tree");
    let (plain, unborn) = (dir.join("plain"), dir.join("unborn"));
    fs::create_dir(&plain).unwrap();
    assert_eq!(built(&plain), with(""), "a directory with no .git");
    fs::create_dir(&unborn).unwrap();
    git(&["init", "-q"], &unborn);
    assert_eq!(built(&unborn), with(""), "a repository with no commit");
    let replaced = dir.join("replaced");
    fs::create_dir(&replaced).unwrap();
    git(&["init", "-q"], &replaced);
    let committed = |text: &str| {
        fs::write(replaced.join("tracked"), text).unwrap();
        git(&["add", "tracked"], &replaced);
        git(&[&author[..], &commit[..]].concat(), &replaced);
        git(&["rev-parse", "HEAD"], &replaced)
    };
    let (stored, other) = (committed("a\n"), committed("b\n"));
    git(&["replace", &stored, &other], &replaced);
    git(&["checkout", "-q", "--detach", &stored], &replaced);
    assert_eq!(
        fs::read_to_string(replaced.join("tracked")).unwrap(),
        "b\n",
        "premise: the checkout of the replaced commit holds the other commit's file"
    );
    assert_eq!(
        built(&replaced),
        with(&format!("{stored}-dirty")),
        "a replacement ref for the checked-out commit"
    );
    fs::write(repo.join("tracked"), "b\n").unwrap();
    assert_eq!(
        built(&repo),
        with(&format!("{head}-dirty")),
        "a changed tracked file"
    );
    fs::write(repo.join(".git/index"), b"no index").unwrap();
    let (status, given) = built(&repo);
    assert_ne!(status, Some(0), "a comparison that fails ends the command");
    assert_eq!(given, None, "and starts no build");
    let _ = fs::remove_dir_all(dir);
}

/// The stand-in for Git commits the staged edit once, ahead of handing on the comparison: the first call that
/// is no `rev-parse`. It writes down the commit and each call in their order, and fails where the commit does.
/// Rejects a comparison with the `HEAD` of its own instant, which finds no change and gives the build the
/// earlier commit's bare name for the later one's files, by whatever path the command read `HEAD`.
#[test]
fn the_help_s_build_command_gives_no_bare_revision_where_a_commit_lands_behind_its_read_of_head() {
    let command = BuildCommand::new("build-command-commit");
    let (repo, committing) = (command.repository(), command.dir.join("committing"));
    let git = |args: &[&str]| command.git(args, &repo);
    fs::create_dir(&committing).unwrap();
    let stand_in = r#"#!/bin/sh
PATH="${PATH#*:}"
case " $* " in
*" rev-parse "*) ;;
*)
    git diff --cached --quiet ||
        { git commit -q -m 'The staged edit.' && echo commit >> "$0.calls"; } || exit 3
    ;;
esac
echo "$*" >> "$0.calls"
exec git "$@"
"#;
    child_writer::written_by_a_child(&committing.join("git"), stand_in, Command::output);
    let path = led_by(&committing, &command.path);
    for (mode, text) in [("-c", "b\n"), ("-ec", "c\n")] {
        let read = git(&["rev-parse", "HEAD"]);
        fs::write(repo.join("tracked"), text).unwrap();
        git(&["add", "tracked"]);
        let ended = command.ended(&path, mode, &repo);
        let calls = fs::read_to_string(committing.join("git.calls")).unwrap_or_default();
        assert_eq!(
            calls.lines().rev().nth(1),
            Some("commit"),
            "premise: the commit landed ahead of the last call, the comparison: {ended:?}: {calls}"
        );
        let behind = git(&["rev-parse", "HEAD^"]);
        assert_eq!(behind, read, "premise: one commit landed");
        let staged = git(&["diff", "--cached", "--name-only"]);
        assert_eq!(staged, "", "premise: nothing is left staged");
        assert_eq!(
            ended,
            (Some(0), Some(format!("{read}-dirty"))),
            "`sh {mode}`"
        );
    }
    let _ = fs::remove_dir_all(&command.dir);
}

/// The command runs in a shell that exports `changed`, behind an edit whose patch is larger than one variable
/// of a program's environment may be. Rejects a command that leaves the patch in that variable: the kernel
/// then refuses to start Cargo.
#[test]
fn the_help_s_build_command_starts_cargo_behind_a_large_edit_in_a_shell_that_exports_changed() {
    let mut command = BuildCommand::new("build-command-exported");
    command.text.insert_str(0, "export changed\n");
    let repo = command.repository();
    let read = command.git(&["rev-parse", "HEAD"], &repo);
    fs::write(repo.join("tracked"), "b\n".repeat(2 << 20)).unwrap();
    for mode in ["-c", "-ec"] {
        assert_eq!(
            command.ended(&command.path, mode, &repo),
            (Some(0), Some(format!("{read}-dirty"))),
            "`sh {mode}`"
        );
    }
    let _ = fs::remove_dir_all(&command.dir);
}

#[track_caller]
fn assert_usage_lines(stderr: &str) {
    let lines: Vec<&str> = stderr.lines().collect();
    assert!(
        lines[0].ends_with("; --help prints the usage and requirements"),
        "the usage line names --help: {stderr}"
    );
    match lines[0].starts_with("kestrike-bind: choose one action; give --wc-manifest") {
        true => {
            assert_eq!(lines.len(), 3, "{stderr}");
            assert!(lines[1].starts_with("kestrike-bind: cause: "), "{stderr}");
            assert!(lines[2].starts_with("kestrike-bind: remedy: "), "{stderr}");
        }
        false => assert_eq!(lines.len(), 1, "{stderr}"),
    }
}

#[test]
fn choose_one_action_names_the_condition_the_request_meets() {
    let dir = scratch("choose-one");
    let state = dir.join("state");
    let usage = "kestrike-bind: choose one action; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu] [--earlier-boot] [--owner-file <file>]; or --release [--volume <id> [--detached] | --record <identity>]; or --move-kept with --state-dir <dir>; and optionally --state-dir <dir> and --other-state-dir <dir>...; --help prints the usage and requirements";
    let cases: [(&[&str], &str); 7] = [
        (
            &[
                "--release",
                "--volume",
                "vol-0123456789abcdef0",
                "--record",
                "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0",
            ],
            "--record came with --volume or --detached",
        ),
        (
            &[
                "--wc-manifest",
                "m",
                "--volume",
                "vol-0123456789abcdef0",
                "--record",
                "eni.id=eni-0123456789abcdef0",
            ],
            "--record came with no --release",
        ),
        (
            &["--release", "--peer", "10.0.0.1"],
            "--release came with --peer, an option of a bind",
        ),
        (
            &["--release", "--earlier-boot"],
            "--release came with --earlier-boot, an option of a bind",
        ),
        (
            &["--wc-manifest", "m"],
            "the command gives none of --release, --volume and --eni",
        ),
        (
            &["--wc-manifest", "m", "--eni", "eni-0123456789abcdef0"],
            "--eni came with no --peer",
        ),
        (
            &[
                "--wc-manifest",
                "m",
                "--volume",
                "vol-0123456789abcdef0",
                "--peer",
                "10.0.0.1",
            ],
            "--peer came with no --eni",
        ),
    ];
    for (extra, cause) in cases {
        let mut args: Vec<&OsStr> = vec!["--state-dir".as_ref(), state.as_os_str()];
        args.extend(extra.iter().map(OsStr::new));
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{extra:?}: {stderr}");
        let lines: Vec<&str> = stderr.lines().collect();
        assert_eq!(lines.len(), 3, "{extra:?}: {stderr}");
        assert_eq!(lines[0], usage, "{extra:?}");
        assert_eq!(
            lines[1],
            format!("kestrike-bind: cause: {cause}"),
            "{extra:?}"
        );
        assert!(
            lines[2].starts_with("kestrike-bind: remedy: "),
            "{extra:?}: {stderr}"
        );
        assert!(!state.exists(), "{extra:?} created the state directory");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Writing help text to `/dev/full` fails with `ENOSPC`, and writing it to
/// a read-only descriptor fails with `EBADF`. The binary exits 1 on either
/// failure with one line beginning `kestrike-bind: the help text: ` on
/// standard error, and exits 1 when standard error is `/dev/full` too.
#[test]
fn a_refused_help_write_exits_one() {
    let dir = scratch("help-refused");
    let state = dir.join("state");
    let args: [&OsStr; 3] = ["--state-dir".as_ref(), state.as_os_str(), "--help".as_ref()];
    let full = || {
        fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap()
    };
    let read_only = dir.join("read-only");
    fs::write(&read_only, b"").unwrap();
    for (what, stdout) in [
        ("/dev/full", full()),
        ("a read-only file", fs::File::open(&read_only).unwrap()),
    ] {
        let output = command(&args).stdout(stdout).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{what}: {stderr}");
        assert!(
            stderr.starts_with("kestrike-bind: the help text: "),
            "{what}: {stderr}"
        );
        assert!(stderr.ends_with('\n'), "{what}: {stderr}");
        assert_eq!(stderr.lines().count(), 1, "{what}: {stderr}");
        assert!(!state.exists(), "{what} created the state directory");
    }
    assert!(fs::read(&read_only).unwrap().is_empty());
    let output = (command(&args).stdout(full()).stderr(full()))
        .status()
        .unwrap();
    assert_eq!(output.code(), Some(1));
    assert!(!state.exists());
    let _ = fs::remove_dir_all(&dir);
}

/// A failed diagnostic write preserves the exit status for the original
/// error. Under a file size limit of 0 bytes with `SIGXFSZ` at its default
/// action, help on a regular file exits 1 with its failure line and an
/// empty file. When `--help` writes to `/dev/full` and its diagnostic goes
/// to a capped regular file, the process exits 1. With standard error on
/// `/dev/full` or on a capped file, a usage refusal ahead of help exits 2
/// and a bind with a missing `--wc-manifest` file exits 1.
#[test]
fn a_refused_line_keeps_the_exit_status() {
    let dir = scratch("refused-line");
    let state = dir.join("state");
    let file = |name: &str| fs::File::create(dir.join(name)).unwrap();
    let full = || {
        fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap()
    };
    let help: [&OsStr; 3] = ["--state-dir".as_ref(), state.as_os_str(), "--help".as_ref()];
    let output = capped(command(&help).current_dir(&dir).stdout(file("help")), 0)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(1),
        "{:?}: {stderr}",
        output.status
    );
    assert!(
        stderr.starts_with("kestrike-bind: the help text: "),
        "{stderr}"
    );
    assert!(stderr.ends_with('\n'), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(fs::read(dir.join("help")).unwrap().is_empty());
    let status = capped(command(&help).current_dir(&dir).stdout(full()), 0)
        .stderr(file("help-error"))
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1), "{status:?}");
    assert!(fs::read(dir.join("help-error")).unwrap().is_empty());
    let absent = dir.join("absent.manifest");
    let bind: [&OsStr; 6] = [
        "--state-dir".as_ref(),
        state.as_os_str(),
        "--wc-manifest".as_ref(),
        absent.as_os_str(),
        "--volume".as_ref(),
        "vol-0123456789abcdef0".as_ref(),
    ];
    for stderr in ["/dev/full", "a capped file"] {
        let refuse = || match stderr {
            "/dev/full" => full(),
            _ => file("refusal"),
        };
        for alias in ["--help", "-h"] {
            for args in [
                &[
                    "--state-dir".as_ref(),
                    state.as_os_str(),
                    "--bogus".as_ref(),
                ][..],
                &[
                    "--state-dir".as_ref(),
                    state.as_os_str(),
                    "--bogus".as_ref(),
                    alias.as_ref(),
                ],
            ] {
                let output = capped(command(args).current_dir(&dir).stderr(refuse()), 0)
                    .output()
                    .unwrap();
                assert_eq!(output.status.code(), Some(2), "{stderr}: {args:?}");
                assert!(output.stdout.is_empty(), "{stderr}: {args:?}");
            }
        }
        let status = capped(command(&bind).current_dir(&dir).stderr(refuse()), 0)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(1), "{stderr}: {status:?}");
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        if unsafe { libc::geteuid() } != 0 {
            assert!(!state.exists(), "{stderr}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A `choose one action` refusal exits 2 even when standard error rejects
/// the cause and remedy lines.
#[test]
fn a_refused_cause_or_remedy_line_keeps_the_exit_status() {
    let dir = scratch("refused-slip");
    let state = dir.join("state");
    let args: [&OsStr; 5] = [
        "--state-dir".as_ref(),
        state.as_os_str(),
        "--release".as_ref(),
        "--peer".as_ref(),
        "10.0.0.1".as_ref(),
    ];
    let taken = bind(&args);
    let stderr = String::from_utf8_lossy(&taken.stderr);
    assert_eq!(taken.status.code(), Some(2), "{stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_usage_lines(&stderr);
    assert_eq!(
        lines.len(),
        3,
        "premise: a first line, a cause and a remedy: {stderr}"
    );
    assert!(lines[1].starts_with("kestrike-bind: cause: "), "{stderr}");
    let first = format!("{}\n", lines[0]);
    let bound = u64::try_from(first.len()).unwrap();
    for (bytes, kept) in [(0, ""), (bound, first.as_str())] {
        let name = format!("slip-{bytes}");
        let file = fs::File::create(dir.join(&name)).unwrap();
        let status = capped(command(&args).current_dir(&dir).stderr(file), bytes)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(2), "limit {bytes}: {status:?}");
        assert_eq!(
            fs::read_to_string(dir.join(&name)).unwrap(),
            kept,
            "limit {bytes}"
        );
    }
    for (what, run) in refusing(&args, Refused::Errors) {
        assert_eq!(run.status.code(), Some(2), "{what}: {:?}", run.status);
        assert!(run.stdout.is_empty(), "{what}");
    }
    assert!(!state.exists());
    let _ = fs::remove_dir_all(&dir);
}

/// A write to the returned pipe end fails with `EPIPE`: its read end is
/// closed.
#[expect(
    clippy::disallowed_methods,
    reason = "the wait for a sibling case's child process, which runs on the host, is bounded with host time"
)]
fn closed_pipe() -> fs::File {
    use std::io::Write;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::time::{Duration, Instant};
    let mut ends = [0; 2];
    // SAFETY: `ends` holds room for the two descriptors `pipe2` writes.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(made, 0, "premise: a pipe");
    // SAFETY: `pipe2` succeeded, so each entry is a descriptor this function owns.
    let (reader, writer) =
        unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    drop(reader);
    let mut writer = fs::File::from(writer);
    // A child that another test thread forks between `pipe2` and this drop
    // holds a copy of the read end until its `execve`, and a write succeeds
    // while a copy is open.
    let deadline = Instant::now() + Duration::from_secs(10);
    let refusal = loop {
        match writer.write(b"x") {
            Err(refusal) => break refusal,
            Ok(_) => assert!(
                Instant::now() < deadline,
                "premise: the pipe's read end stayed open for ten seconds"
            ),
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        refusal.raw_os_error(),
        Some(libc::EPIPE),
        "premise: a pipe whose reader has gone"
    );
    writer
}

#[derive(Clone, Copy, Debug)]
enum Refused {
    Output,
    Errors,
}

fn refusing(args: &[&OsStr], refused: Refused) -> [(&'static str, Output); 2] {
    use std::io::Write;
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    let sinks = [
        ("/dev/full", full.unwrap(), libc::ENOSPC),
        ("a closed pipe", closed_pipe(), libc::EPIPE),
    ];
    sinks.map(|(what, mut sink, errno)| {
        let error = sink.write(b"x").unwrap_err();
        assert_eq!(error.raw_os_error(), Some(errno), "premise: {what}");
        let mut command = command(args);
        match refused {
            Refused::Output => command.stdout(sink),
            Refused::Errors => command.stderr(sink),
        };
        (what, command.output().unwrap())
    })
}

#[test]
fn help_exits_0_with_its_whole_text_over_a_standard_error_that_refuses_every_write() {
    let text = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/help/kestrike-bind.md"
    ))
    .unwrap();
    for (what, run) in refusing(&["--help".as_ref()], Refused::Errors) {
        assert_eq!(run.status.code(), Some(0), "{what}: {:?}", run.status);
        assert_eq!(first_difference(&run.stdout, &text), None, "{what}");
    }
}

#[test]
fn a_refusal_exits_1_over_a_stream_that_refuses_every_write() {
    let dir = scratch("refusing-streams");
    let state = dir.join("state");
    let absent = dir.join("absent.manifest");
    let bind: [&OsStr; 6] = [
        "--state-dir".as_ref(),
        state.as_os_str(),
        "--wc-manifest".as_ref(),
        absent.as_os_str(),
        "--volume".as_ref(),
        "vol-0123456789abcdef0".as_ref(),
    ];
    for refused in [Refused::Output, Refused::Errors] {
        for (what, run) in refusing(&bind, refused) {
            assert_eq!(
                run.status.code(),
                Some(1),
                "a bind that the privilege check or a later check refuses, {refused:?} on {what}: {:?}",
                run.status
            );
            match refused {
                Refused::Output => {
                    let stderr = String::from_utf8_lossy(&run.stderr);
                    assert!(
                        stderr.starts_with("kestrike-bind: ") && stderr.ends_with('\n'),
                        "{what}: standard error takes the refusal's line: {stderr}"
                    );
                }
                Refused::Errors => assert!(run.stdout.is_empty(), "{what}"),
            }
        }
    }
    for (what, run) in refusing(&["--help".as_ref()], Refused::Output) {
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.code(), Some(1), "{what}: {:?}", run.status);
        assert!(
            stderr.starts_with("kestrike-bind: the help text: "),
            "{what}: {stderr}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_usage_refusal_exits_2_over_a_stream_that_refuses_every_write() {
    for refused in [Refused::Output, Refused::Errors] {
        for (what, run) in refusing(&["--bogus".as_ref()], refused) {
            assert_eq!(
                run.status.code(),
                Some(2),
                "{refused:?} on {what}: {:?}",
                run.status
            );
            match refused {
                Refused::Output => {
                    let stderr = String::from_utf8_lossy(&run.stderr);
                    assert!(
                        stderr.starts_with(
                            "kestrike-bind: unknown argument --bogus; give --wc-manifest"
                        ),
                        "{what}: standard error takes the usage line: {stderr}"
                    );
                    assert_usage_lines(&stderr);
                }
                Refused::Errors => assert!(run.stdout.is_empty(), "{what}"),
            }
        }
    }
}

#[test]
fn a_bus_fault_outside_every_mapped_bar_ends_the_program_by_sigbus() {
    let dir = scratch("bus-fault");
    bus_fault::a_bus_fault_at_exit_ends_the_program_by_sigbus(
        &dir,
        env!("CARGO_BIN_EXE_kestrike-bind"),
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_stream_closed_at_the_start_leaves_help_at_0_and_a_usage_refusal_at_2() {
    use std::os::unix::process::CommandExt;
    let text = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/help/kestrike-bind.md"
    ))
    .unwrap();
    let closed = |word: &str, descriptor: libc::c_int| {
        let mut command = command(&[word.as_ref()]);
        // SAFETY: The hook calls the async-signal-safe `close` between fork and exec.
        unsafe {
            command.pre_exec(move || match libc::close(descriptor) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        command.output().unwrap()
    };
    let help = closed("--help", 1);
    assert_eq!(
        (help.status.code(), help.stderr.as_slice()),
        (Some(0), &[][..]),
        "help with standard output closed at the start"
    );
    let help = closed("--help", 2);
    assert_eq!(help.status.code(), Some(0), "{:?}", help.status);
    assert_eq!(first_difference(&help.stdout, &text), None);
    for descriptor in [1, 2] {
        let usage = closed("--bogus", descriptor);
        assert_eq!(
            (usage.status.code(), usage.stdout.as_slice()),
            (Some(2), &[][..]),
            "a usage refusal with descriptor {descriptor} closed at the start"
        );
    }
}

/// `format-set` through the binary.
mod format_set {
    use super::*;

    /// `kestrike-bind format-set` prints the set the binder's build declares, under the SHA-256 of the binder's
    /// own file, and exits 0 ahead of the privilege check, so a user other than root reads it, and the
    /// inspector's `format-compare` reads the set. A copy that may not read its own file prints no set and ends
    /// 2. A word behind `format-set` other than `--version` and `-V`, which answer the version, is a usage
    /// refusal: status 2, no set and the usage line, whose text stands written out here, also where that line
    /// cannot be written, on a device that takes no byte and at the process's file size limit.
    /// `format-set` behind `--release` is an unknown argument. The two refused command lines that name a release
    /// name a state directory of the case's own, which stays absent: a binder that took either for a release
    /// would work on that directory and on no other. The word `build` is an unknown argument as well, with
    /// status 2 and no set: a binder that answered it with its set would print one.
    /// The help's table of statuses holds the word in its row of status 0 and, in its row of status 2, the
    /// sentence that tells a set that did not print from a usage error. A state directory named
    /// `format-set` is a value behind `--state-dir` and no word: `--state-dir format-set --move-kept`
    /// reaches the move, which ends 0 with its own line and no set.
    /// One proof needs an effective user that is not root, since root passes the privilege check: that the
    /// word is answered ahead of that check. As root the case holds every other end above and does not run
    /// that proof: it says so, and it fails where `KESTRIKE_REQUIRE_BODY` is set.
    #[test]
    fn format_set_prints_the_binder_s_set_with_no_privilege_and_refuses_a_word_behind_it() {
        let binder: &Path = env!("CARGO_BIN_EXE_kestrike-bind").as_ref();
        let set = format_set_word::printed_set(binder, "kestrike-bind");
        format_set_word::read_by_format_compare(
            env!("CARGO_BIN_EXE_kestrike-inspect").as_ref(),
            &set,
        );
        format_set_word::an_unread_executable_prints_no_set(binder, "kestrike-bind");
        format_set_refusal::ends_2_where_standard_error_takes_no_byte(binder);
        let dir = scratch("format-set-refused");
        let state = dir.join("state");
        let named: [&OsStr; 2] = ["--state-dir".as_ref(), state.as_os_str()];
        let word: &OsStr = "format-set".as_ref();
        let refused = bind(&[word, "--release".as_ref(), named[0], named[1]]);
        assert_eq!(refused.status.code(), Some(2));
        assert_eq!(refused.stdout, b"");
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            "kestrike-bind: format-set takes no argument; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu] [--earlier-boot] [--owner-file <file>]; or --release [--volume <id> [--detached] | --record <identity>]; or --move-kept with --state-dir <dir>; and optionally --state-dir <dir> and --other-state-dir <dir>...; --help prints the usage and requirements\n"
        );
        let behind = bind(&[named[0], named[1], "--release".as_ref(), word]);
        assert_eq!(behind.status.code(), Some(2));
        assert_eq!(behind.stdout, b"");
        assert!(
            String::from_utf8_lossy(&behind.stderr).contains("unknown argument format-set"),
            "{behind:?}"
        );
        assert!(!state.exists(), "a refused command line made {state:?}");
        let unknown = bind(&["build".as_ref()]);
        assert_eq!(unknown.status.code(), Some(2));
        assert_eq!(unknown.stdout, b"");
        assert!(
            String::from_utf8_lossy(&unknown.stderr)
                .starts_with("kestrike-bind: unknown argument build; "),
            "{unknown:?}"
        );
        let _ = fs::remove_dir_all(&dir);
        let help = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/help/kestrike-bind.md"
        ))
        .unwrap();
        let row = |status: &str| {
            let opens = format!("| {status} | ");
            let rows: Vec<&str> = (help.lines())
                .filter(|line| line.starts_with(&opens))
                .collect();
            assert_eq!(rows.len(), 1, "the help's row of status {status}");
            rows[0]
        };
        assert!(
            row("0").contains("`format-set` that prints its set"),
            "the help's row of status 0 names the word"
        );
        assert!(
            row("2").contains(
                "A valid `format-set` that did not print a complete set also exits 2. This is not a usage error; its diagnostic, if any, is its own, never the usage line."
            ),
            "the help's row of status 2 tells a set that did not print from a usage error"
        );
        let named = move_scratch("format-set-named");
        state_dir(&named.join("format-set"));
        let moved = command(&["--state-dir".as_ref(), word, "--move-kept".as_ref()])
            .current_dir(&named)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert_eq!(
            (
                moved.status.code(),
                String::from_utf8_lossy(&moved.stdout),
                String::from_utf8_lossy(&moved.stderr)
            ),
            (
                Some(0),
                "move-kept: 0 moved; \"format-set\" synced\n".into(),
                "".into()
            ),
            "a state directory named format-set reaches the move; a binder that took the name for the word \
             prints a set or refuses the line"
        );
        let _ = fs::remove_dir_all(&named);
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        if unsafe { libc::geteuid() } == 0 {
            format_set_word::not_run(
                "the effective user is root, which passes the privilege check, so the set's run shows no answer ahead of that check",
            );
        }
    }

    /// `kestrike-bind format-set` reads its digest through `/proc/self/exe`, which still refers to the
    /// running executable after its name is unlinked.
    #[test]
    fn format_set_of_an_unlinked_binder_prints_the_digest_of_the_file_the_kernel_started() {
        format_set_word::an_unlinked_executable_prints_its_own_digest(
            env!("CARGO_BIN_EXE_kestrike-bind").as_ref(),
        );
    }
}

/// `--release` accepts `--other-state-dir`: the request passes argument
/// validation and stops at a later check, the privilege check or the state
/// directory's trust check, with status 1 rather than usage status 2.
#[test]
fn release_accepts_other_owners_state_directories() {
    let dir = scratch("release-others");
    let (own, other) = (dir.join("own"), dir.join("other"));
    let output = bind(&[
        "--release".as_ref(),
        "--state-dir".as_ref(),
        own.as_os_str(),
        "--other-state-dir".as_ref(),
        other.as_os_str(),
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(!stderr.contains("choose one action"), "{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// Every invalid request exits 2 with the usage line before the privilege
/// check, so the isolated state directory it names stays absent and the
/// process exits ahead of every kernel and metadata step: a bind with a
/// volume or an ENI but no manifest, a release with a volume outside its
/// grammar, an ENI, a
/// manifest, `--allow-no-iommu` or a peer, a missing
/// action, an ENI without peers or peers without an ENI, a missing value
/// for a path or textual option, an unknown option, a non-UTF-8 option name,
/// volume, ENI or peer, a volume, ENI or peer outside its grammar, and a
/// single-valued option given twice. Every case names the isolated state
/// directory first, so every case runs against that directory.
#[test]
fn every_invalid_request_exits_with_usage_before_any_effect() {
    let dir = scratch("invalid");
    let state = dir.join("state");
    let manifest = dir.join("manifest.json");
    let non_utf8 = OsStr::from_bytes(b"\xff");
    let common: [&OsStr; 2] = ["--state-dir".as_ref(), state.as_os_str()];
    let cases: Vec<Vec<&OsStr>> = vec![
        vec!["--volume".as_ref(), "vol-0123456789abcdef0".as_ref()],
        vec![
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--volume".as_ref(),
            "volume-0123456789abcdef0".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
        ],
        vec!["--release".as_ref(), "--allow-no-iommu".as_ref()],
        vec![
            "--release".as_ref(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec!["--release".as_ref(), "--peer".as_ref(), "10.0.0.2".as_ref()],
        vec![],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec!["--release".as_ref(), "--other-state-dir".as_ref()],
        vec!["--release".as_ref(), "--record".as_ref()],
        vec!["--release".as_ref(), "--record".as_ref(), non_utf8],
        vec![
            "--release".as_ref(),
            "--record".as_ref(),
            "nvme.volume=vol-0123456789abcdef0".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--record".as_ref(),
            "eni.id=eni-0123456789abcdef0".as_ref(),
            "--record".as_ref(),
            "eni.id=eni-0123456789abcdef0".as_ref(),
        ],
        vec![
            "--record".as_ref(),
            "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--record".as_ref(),
            "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0".as_ref(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--record".as_ref(),
            "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0".as_ref(),
            "--detached".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--record".as_ref(),
            "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
        ],
        vec![
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--wc-manifest".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "foo".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "--release".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-xyz".as_ref(),
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--volume".as_ref(),
            "vol-0fedcba9876543210".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec!["--release".as_ref(), "--bogus".as_ref()],
        vec!["--release".as_ref(), "--detached".as_ref()],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--detached".as_ref(),
        ],
        vec!["--move-kept".as_ref(), "--detached".as_ref()],
        vec!["--release".as_ref(), non_utf8],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            non_utf8,
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            non_utf8,
            "--peer".as_ref(),
            "10.0.0.2".as_ref(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            non_utf8,
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--eni".as_ref(),
            "eni-0123456789abcdef0".as_ref(),
            "--peer".as_ref(),
            "not-an-address".as_ref(),
        ],
    ];
    for case in cases {
        let args: Vec<&OsStr> = common.iter().copied().chain(case.iter().copied()).collect();
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case:?}: {stderr}");
        assert!(
            stderr.contains("; give --wc-manifest"),
            "{case:?}: {stderr}"
        );
        assert_usage_lines(&stderr);
        assert!(!state.exists(), "{case:?} created the state directory");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_state_directory_word_exits_with_usage_ahead_of_the_privilege_check() {
    let empty: [&OsStr; 3] = ["--release".as_ref(), "--state-dir".as_ref(), "".as_ref()];
    let output = bind(&empty);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.starts_with("kestrike-bind: --state-dir needs a path; give --wc-manifest"),
        "{stderr}"
    );
    assert_usage_lines(&stderr);
}

#[test]
fn a_kind_or_serial_outside_its_grammar_twice_without_a_volume_or_with_release_exits_with_usage() {
    let dir = scratch("kind-serial");
    let state = dir.join("state");
    let manifest = dir.join("manifest.json");
    let bind_volume = |extra: &[&str]| -> Vec<OsString> {
        let mut args: Vec<OsString> = ["--state-dir".into(), state.clone().into_os_string()].into();
        args.extend(["--wc-manifest".into(), manifest.clone().into_os_string()]);
        args.extend(["--volume", "vol-0123456789abcdef0"].map(OsString::from));
        args.extend(extra.iter().map(OsString::from));
        args
    };
    let long = "A".repeat(21);
    let mut cases: Vec<Vec<OsString>> = [
        &["--kind", "ssd"][..],
        &["--kind", "EBS"],
        &["--kind", ""],
        &["--kind"],
        &["--kind", "ebs", "--kind", "ebs"],
        &["--kind", "nvme", "--kind", "hdd"],
        &["--serial", ""],
        &["--serial", "AWS 1"],
        &["--serial", "AWS=1"],
        &["--serial", long.as_str()],
        &["--serial"],
        &["--serial", "AWS1", "--serial", "AWS1"],
    ]
    .iter()
    .map(|extra| bind_volume(extra))
    .collect();
    cases.push(
        bind_volume(&["--serial"])
            .into_iter()
            .chain([OsString::from_vec(b"\xff".to_vec())])
            .collect(),
    );
    cases.push(
        bind_volume(&["--kind"])
            .into_iter()
            .chain([OsString::from_vec(b"\xff".to_vec())])
            .collect(),
    );
    let state_arg = || ["--state-dir".into(), state.clone().into_os_string()];
    for extra in [
        &["--release", "--kind", "ebs"][..],
        &["--release", "--serial", "AWS1"],
        &[
            "--wc-manifest",
            "m",
            "--kind",
            "nvme",
            "--eni",
            "eni-0123456789abcdef0",
            "--peer",
            "10.0.0.2",
        ],
        &[
            "--wc-manifest",
            "m",
            "--serial",
            "AWS1",
            "--eni",
            "eni-0123456789abcdef0",
            "--peer",
            "10.0.0.2",
        ],
        &[
            "--release",
            "--volume",
            "vol-0123456789abcdef0",
            "--kind",
            "ebs",
        ],
        &[
            "--wc-manifest",
            "m",
            "--serial",
            "AWS1",
            "--volume",
            "vol-0123456789ABCDEF0",
        ],
        &[
            "--wc-manifest",
            "m",
            "--volume",
            "vol-0123456789abcdef01",
            "--kind",
            "nvme",
            "--serial",
            "AWS1",
        ],
        &[
            "--wc-manifest",
            "m",
            "--volume",
            "vol0123456789abcdef01",
            "--kind",
            "nvme",
            "--serial",
            "AWS1",
        ],
        &[
            "--wc-manifest",
            "m",
            "--kind",
            "hdd",
            "--serial",
            "AWS1F2E3D4C5B6A7980",
            "--volume",
            "vol-0123456789abcdef01",
        ],
    ] {
        cases.push(
            state_arg()
                .into_iter()
                .chain(extra.iter().map(OsString::from))
                .collect(),
        );
    }
    for case in cases {
        let args: Vec<&OsStr> = case.iter().map(OsString::as_os_str).collect();
        let output = command(&args).current_dir(&dir).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{case:?}: {stderr}");
        assert!(
            stderr.contains("; give --wc-manifest")
                && stderr.contains("[--kind <ebs|nvme|hdd>] [--serial <text>]"),
            "{case:?}: {stderr}"
        );
        assert_usage_lines(&stderr);
        assert!(!state.exists(), "{case:?} created the state directory");
        if case.iter().any(|arg| arg == "--eni") {
            assert!(
                stderr.contains("--kind and --serial need --volume"),
                "{case:?}: {stderr}"
            );
        }
        if case.len() >= 2
            && case[case.len() - 2] == "--kind"
            && case[case.len() - 1].to_str().is_none()
        {
            assert!(stderr.contains("--kind needs UTF-8"), "{case:?}: {stderr}");
        }
        if case.iter().any(|arg| {
            arg == "vol-0123456789ABCDEF0"
                || arg == "vol-0123456789abcdef01"
                || arg == "vol0123456789abcdef01"
        }) {
            assert!(
                stderr.contains(
                    "--volume with --serial needs vol or vol- followed by 1 to 17 lowercase hexadecimal digits"
                ),
                "{case:?}: {stderr}"
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A non-UTF-8 path value passes argument validation as a path: a release
/// whose state directory names bytes that are not UTF-8, with the volume
/// it expects named in either form of the ID or with none, and a bind whose
/// manifest and state directory do, each stop at a later check with status
/// 1, with the privilege check's message when the test runs unprivileged.
#[test]
fn non_utf8_paths_and_valid_requests_pass_argument_validation() {
    let dir = scratch("paths");
    let state = dir.join(OsString::from_vec(b"state-\xff".to_vec()));
    let manifest = dir.join(OsString::from_vec(b"manifest-\xfe.json".to_vec()));
    for args in [
        vec![
            "--release".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--release".as_ref(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--release".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
            "--volume".as_ref(),
            "vol0123456789abcdef0".as_ref(),
        ],
        vec![
            "--release".as_ref(),
            "--detached".as_ref(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--earlier-boot".as_ref(),
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--kind".as_ref(),
            "ebs".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--kind".as_ref(),
            "nvme".as_ref(),
            "--serial".as_ref(),
            "AWS1F2E3D4C5B6A7980".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol0123456789abcdef0".as_ref(),
            "--kind".as_ref(),
            "nvme".as_ref(),
            "--serial".as_ref(),
            "AWS1F2E3D4C5B6A7980".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0".as_ref(),
            "--kind".as_ref(),
            "nvme".as_ref(),
            "--serial".as_ref(),
            "AWS1F2E3D4C5B6A7980".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef01".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
        vec![
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789ABCDEF0".as_ref(),
            "--kind".as_ref(),
            "hdd".as_ref(),
            "--state-dir".as_ref(),
            state.as_os_str(),
        ],
    ] {
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(
            !stderr.contains("; give --wc-manifest"),
            "{args:?}: {stderr}"
        );
        // SAFETY: reads the effective user ID.
        if unsafe { libc::geteuid() } != 0 {
            assert!(stderr.contains("must run as root"), "{args:?}: {stderr}");
            assert!(!state.exists());
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

const MOVE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

fn move_scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
        .join(".tmp/kestrike-bind-cli-move");
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    kestrike::bind::prepare_state_dir(&base, owner)
        .expect("premise: a base the move's path rule admits");
    scratch::own_dir(&base, &format!("bind-cli-{name}"), 0o700)
}

#[expect(
    clippy::disallowed_methods,
    reason = "the wait for the binary's process, which runs on the host, is bounded with host time"
)]
fn move_kept(cwd: &std::path::Path, state: &OsStr) -> (Option<i32>, String, String) {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = command(&["--move-kept".as_ref(), "--state-dir".as_ref(), state])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("premise: the binary starts");
    let until = std::time::Instant::now() + MOVE_DEADLINE;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() >= until {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the move ran past its deadline of {MOVE_DEADLINE:?}");
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let mut streams = [Vec::new(), Vec::new()];
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut streams[0])
        .unwrap();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut streams[1])
        .unwrap();
    let [out, err] = streams.map(|bytes| String::from_utf8(bytes).expect("the lines are UTF-8"));
    (status.code(), out, err)
}

fn state_dir(at: &std::path::Path) {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    fs::DirBuilder::new().mode(0o700).create(at).unwrap();
    let lock = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(at.join("bind.lock"));
    lock.expect("premise: the lock file of a directory that a bind used");
}

fn listed(dir: &std::path::Path) -> Vec<OsString> {
    let mut names: Vec<OsString> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

#[test]
fn move_kept_takes_the_state_directory_alone() {
    let dir = move_scratch("move-usage");
    let state = dir.join("state");
    state_dir(&state);
    fs::write(state.join("mappings.tmp"), b"abc").unwrap();
    let usage = "kestrike-bind: choose one action; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu] [--earlier-boot] [--owner-file <file>]; or --release [--volume <id> [--detached] | --record <identity>]; or --move-kept with --state-dir <dir>; and optionally --state-dir <dir> and --other-state-dir <dir>...; --help prints the usage and requirements";
    let with: [&OsStr; 2] = ["--state-dir".as_ref(), state.as_os_str()];
    let cases: [(Vec<&OsStr>, &str); 5] = [
        (vec![], "--move-kept came with no --state-dir"),
        (
            vec![
                with[0],
                with[1],
                "--record".as_ref(),
                "eni.id=eni-0123456789abcdef0".as_ref(),
            ],
            "--move-kept came with --record, which a bind or a release takes",
        ),
        (
            vec![with[0], with[1], "--earlier-boot".as_ref()],
            "--move-kept came with --earlier-boot, which a bind or a release takes",
        ),
        (
            vec![with[0], with[1], "--release".as_ref()],
            "--move-kept came with --release, which a bind or a release takes",
        ),
        (
            vec![
                with[0],
                with[1],
                "--other-state-dir".as_ref(),
                dir.as_os_str(),
                "--volume".as_ref(),
                "vol-0123456789abcdef0".as_ref(),
            ],
            "--move-kept came with --volume, --other-state-dir, which a bind or a release takes",
        ),
    ];
    for (extra, cause) in cases {
        let mut args: Vec<&OsStr> = vec!["--move-kept".as_ref()];
        args.extend(extra);
        let output = bind(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = stderr.lines().collect();
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert_eq!(lines.len(), 3, "{args:?}: {stderr}");
        assert_eq!(
            (lines[0], lines[1]),
            (usage, format!("kestrike-bind: cause: {cause}").as_str()),
            "a move that takes a default directory or a bind's words acts on a directory nobody named"
        );
        assert!(output.stdout.is_empty(), "{args:?}");
    }
    let after = listed(&state);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(after, ["bind.lock", "mappings.tmp"].map(OsString::from));
}

#[test]
fn move_kept_prints_each_name_escaped_on_one_line_for_a_directory_named_with_a_line_feed_a_dash_or_a_byte_outside_utf_8()
 {
    let dir = move_scratch("move-names");
    let entry = OsString::from_vec(b"mappings.tmp\xff".to_vec());
    let beside = [
        OsString::from("-mappings.tmp"),
        OsString::from("mappings.tmp\nq"),
    ];
    let cases: [(&[u8], &str); 3] = [
        (b"sta\nte", r#"/sta\nte""#),
        (b"-state", r#""-state""#),
        (b"st\xffate", r#"/st\xffate""#),
    ];
    for (name, shown) in cases {
        let name = OsString::from_vec(name.to_vec());
        let state = dir.join(&name);
        state_dir(&state);
        fs::write(state.join(&entry), b"abc").unwrap();
        for other in &beside {
            fs::write(state.join(other), b"abc").unwrap();
        }
        let given = match name.as_bytes().first() {
            Some(b'-') => name.clone(),
            _ => state.clone().into_os_string(),
        };
        let (status, out, err) = move_kept(&dir, &given);
        let lines: Vec<&str> = out.lines().collect();
        let after = listed(&state);
        assert_eq!(
            (status, lines.len(), err.as_str()),
            (Some(0), 2, ""),
            "a move that prints a name as it stands breaks its line at the line feed: {out}"
        );
        let moved =
            r#"moved the staging entry "mappings.tmp\xFF" to "mappings.tmp\xFF.legacy" in "#;
        assert!(
            lines[0].starts_with(moved)
                && lines[0].contains(&format!("{shown}: regular file, user "))
                && lines[0].contains(", names 1, bytes 3, device ")
                && lines[0].ends_with(&format!(", sha256 {ABC_SHA256}")),
            "{name:?}: {out}"
        );
        assert!(
            lines[1].starts_with("move-kept: 1 moved; \"")
                && lines[1].ends_with(&format!("{shown} synced")),
            "{name:?}: {out}"
        );
        let mut expected = vec![
            beside[0].clone(),
            OsString::from("bind.lock"),
            beside[1].clone(),
            OsString::from_vec(b"mappings.tmp\xff.legacy".to_vec()),
        ];
        expected.sort();
        assert_eq!(
            after, expected,
            "{name:?}: a move that reads a leading dash as an option, or a name as text, takes another entry"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the case binds a socket of the host's file system as the entry the binary moves"
)]
fn move_kept_ends_at_0_inside_its_deadline_over_an_empty_file_a_fifo_with_no_writer_a_socket_a_directory_and_a_link()
 {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{DirBuilderExt, symlink};
    for round in 0..20 {
        let dir = move_scratch("move-types");
        let state = dir.join("state");
        state_dir(&state);
        fs::write(state.join("mappings.tmp"), b"").unwrap();
        let fifo = std::ffi::CString::new(state.join("authority.tmp").as_os_str().as_bytes());
        let fifo = fifo.unwrap();
        // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        // The bind goes through the open directory, so its path fits a socket address whatever the scratch root's length.
        let held = fs::File::open(&state).unwrap();
        let through = format!("/proc/self/fd/{}/ready.tmp", held.as_raw_fd());
        let socket = std::os::unix::net::UnixListener::bind(&through).unwrap_or_else(|error| {
            let (kind, length) = (error.kind(), through.len());
            panic!("the socket's bind at a path of {length} bytes, {through}: {kind:?}: {error}")
        });
        drop(held);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(state.join("end.tmp"))
            .unwrap();
        symlink("absent", state.join("host.key.tmp")).unwrap();
        let (status, out, err) = move_kept(&dir, state.as_os_str());
        drop(socket);
        let after = listed(&state);
        let _ = fs::remove_dir_all(&dir);
        let kinds: Vec<&str> = (out.lines())
            .filter(|line| line.starts_with("moved the staging entry "))
            .filter_map(|line| line.split_once(": ")?.1.split(", user ").next())
            .collect();
        assert_eq!(
            (status, err.as_str(), kinds),
            (
                Some(0),
                "",
                vec![
                    "FIFO",
                    "directory",
                    "symbolic link",
                    "regular file",
                    "socket"
                ]
            ),
            "round {round}: a move that opens an entry for data waits on the FIFO's writer: {out}"
        );
        assert!(
            out.contains(", bytes 0, ") && out.contains(&format!(", sha256 {EMPTY_SHA256}\n")),
            "round {round}: a move that reads the type as stat prints it reads `regular empty file`: {out}"
        );
        assert!(
            out.ends_with(" synced\n") && out.contains("\nmove-kept: 5 moved; "),
            "{out}"
        );
        assert_eq!(
            after,
            [
                "authority.tmp.legacy",
                "bind.lock",
                "end.tmp.legacy",
                "host.key.tmp.legacy",
                "mappings.tmp.legacy",
                "ready.tmp.legacy"
            ]
            .map(OsString::from),
            "round {round}"
        );
    }
}

#[test]
fn move_kept_beside_a_process_that_holds_the_lock_exits_1_with_the_lock_s_code_and_renames_nothing()
{
    for round in 0..20 {
        let dir = move_scratch("move-held");
        let state = dir.join("state");
        state_dir(&state);
        fs::write(state.join("mappings.tmp"), b"abc").unwrap();
        let holder = fs::OpenOptions::new()
            .write(true)
            .open(state.join("bind.lock"))
            .unwrap();
        holder
            .try_lock()
            .expect("premise: this process takes the lock");
        let (status, out, err) = move_kept(&dir, state.as_os_str());
        let beside = listed(&state);
        holder.unlock().unwrap();
        let (freed, _, _) = move_kept(&dir, state.as_os_str());
        let _ = fs::remove_dir_all(&dir);
        let held = format!(
            "kestrike-bind: Lock(Kind(WouldBlock)): operation would block\nkestrike-bind: a bind, a release, a client, a soak or an owner holds the lock of {state:?}; run the command again once that process has ended\nkestrike-bind: move-kept: refused, nothing moved\n"
        );
        assert_eq!(
            (status, out.as_str(), err),
            (Some(1), "", held),
            "round {round}: a move that takes no lock renames an entry under the process that writes the directory"
        );
        assert_eq!(beside, ["bind.lock", "mappings.tmp"].map(OsString::from));
        assert_eq!(freed, Some(0), "round {round}");
    }
}

#[test]
fn move_kept_exits_3_where_a_rename_fails_behind_one_that_moved_and_1_where_nothing_moved() {
    let dir = move_scratch("move-stopped");
    let state = dir.join("state");
    state_dir(&state);
    let long = OsString::from_vec([&b"mappings.tmp"[..], &[0xff; 240]].concat());
    fs::write(state.join("mappings.tmp"), b"abc").unwrap();
    fs::write(state.join(&long), b"abc").unwrap();
    let (status, out, err) = move_kept(&dir, state.as_os_str());
    let (again, quiet, refused) = move_kept(&dir, state.as_os_str());
    let after = listed(&state);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (status, out.lines().count(), err.lines().count()),
        (Some(3), 1, 2),
        "a move with one status for both ends tells an operator that nothing moved over a moved entry: {err}"
    );
    assert!(
        err.contains("\": its rename to \"mappings.tmp\\xFF")
            && err.contains("failed: File name too long (os error 36); escalate")
            && err.ends_with("kestrike-bind: move-kept: stopped after 1 renames with its directory syncs incomplete\n"),
        "{err}"
    );
    assert_eq!(
        (again, quiet.as_str()),
        (Some(1), ""),
        "the second run renames nothing: {refused}"
    );
    assert!(
        refused.ends_with("kestrike-bind: move-kept: refused, nothing moved\n"),
        "{refused}"
    );
    assert_eq!(
        after,
        [
            OsString::from("bind.lock"),
            OsString::from("mappings.tmp.legacy"),
            long
        ]
    );
}

#[test]
fn move_kept_exits_1_over_a_followed_link_or_a_directory_with_no_lock_file_and_0_with_nothing_to_move()
 {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let dir = move_scratch("move-refused");
    let state = dir.join("state");
    state_dir(&state);
    let link =
        "authority-refused-0000000000000000000000000000000000000000000000000000000000000000.tmp";
    symlink("absent", state.join(link)).unwrap();
    fs::write(state.join("mappings.tmp"), b"abc").unwrap();
    let (status, out, err) = move_kept(&dir, state.as_os_str());
    let beside = listed(&state);
    fs::remove_file(state.join(link)).unwrap();
    fs::remove_file(state.join("mappings.tmp")).unwrap();
    let (empty, verdict, quiet) = move_kept(&dir, state.as_os_str());
    let bare = dir.join("bare");
    fs::DirBuilder::new().mode(0o700).create(&bare).unwrap();
    let (unlocked, _, unmade) = move_kept(&dir, bare.as_os_str());
    let made = listed(&bare);
    let _ = fs::remove_dir_all(&dir);
    let left = format!(
        "kestrike-bind: left the staging entry {link:?} in {state:?}: a symbolic link at a name where a soak's receipt check follows a link, under a .legacy name as well; escalate with this output to the owner of the host's bindings\nkestrike-bind: move-kept: refused, nothing moved\n"
    );
    assert_eq!(
        (status, out.as_str(), err),
        (Some(1), "", left),
        "a move that renames the link leaves the receipt check's refusal standing"
    );
    assert_eq!(
        beside,
        [link, "bind.lock", "mappings.tmp"].map(OsString::from)
    );
    assert_eq!(
        (empty, verdict, quiet.as_str()),
        (
            Some(0),
            format!("move-kept: 0 moved; {state:?} synced\n"),
            ""
        ),
    );
    assert_eq!(
        (unlocked, made),
        (Some(1), Vec::new()),
        "a move that makes a lock file leaves one in a mistyped directory: {unmade}"
    );
    assert!(
        unmade.starts_with("kestrike-bind: Lock(Custom { kind: NotFound,"),
        "{unmade}"
    );
}

#[test]
fn move_kept_exits_1_over_a_link_that_leads_to_an_entry_it_would_move_and_names_the_link_and_the_entry()
 {
    use std::os::unix::fs::symlink;
    let dir = move_scratch("move-led");
    let state = dir.join("state");
    state_dir(&state);
    fs::write(state.join("mappings.tmp"), b"abc").unwrap();
    symlink("mappings.tmp", state.join("host.key")).unwrap();
    let (status, out, err) = move_kept(&dir, state.as_os_str());
    let beside = listed(&state);
    let resolves = fs::metadata(state.join("host.key")).is_ok();
    fs::remove_file(state.join("host.key")).unwrap();
    let (alone, _, quiet) = move_kept(&dir, state.as_os_str());
    let moved = listed(&state);
    let _ = fs::remove_dir_all(&dir);
    let led = format!(
        "kestrike-bind: the symbolic link \"host.key\" in {state:?} leads to the staging entry \"mappings.tmp\" in {state:?}, and a move of that entry leaves the link with no target; escalate with this output to the owner of the host's bindings\nkestrike-bind: move-kept: refused, nothing moved\n"
    );
    assert_eq!(
        (status, out.as_str(), err),
        (Some(1), "", led),
        "a move that renames the entry leaves the link with no target, and a soak's receipt check then refuses over the link"
    );
    assert_eq!(
        (beside, resolves),
        (
            ["bind.lock", "host.key", "mappings.tmp"]
                .map(OsString::from)
                .to_vec(),
            true
        )
    );
    assert_eq!(
        (alone, quiet.as_str(), moved),
        (
            Some(0),
            "",
            ["bind.lock", "mappings.tmp.legacy"]
                .map(OsString::from)
                .to_vec()
        ),
        "the same entry moves once no link leads to it"
    );
}
#[test]
fn the_bind_unit_takes_no_restart_behind_the_exit_status_of_a_refused_command_line() {
    let unit = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/kestrike-bind.service"
    ))
    .unwrap();
    let settings = || unit.lines().filter_map(|line| line.split_once('='));
    let kept: Vec<&str> = settings()
        .filter(|(key, _)| key.trim() == "RestartPreventExitStatus")
        .map(|(_, value)| value)
        .collect();
    assert!(
        !settings().any(|(key, _)| key.trim() == "SuccessExitStatus"),
        "the unit names an exit status of a refusal a success"
    );
    let [kept] = kept[..] else {
        panic!(
            "the unit holds {} RestartPreventExitStatus= lines",
            kept.len()
        );
    };
    let kept: Vec<i32> = (kept.split_whitespace())
        .map(|status| status.parse().expect("an exit status"))
        .collect();
    let dir = scratch("unit-exit");
    let state = dir.join("state");
    let manifest = dir.join("absent-manifest");
    let full: [&OsStr; 4] = [
        manifest.as_os_str(),
        state.as_os_str(),
        "vol-0123456789abcdef0".as_ref(),
        "ebs".as_ref(),
    ];
    let words = |unset: Option<usize>| -> Vec<&OsStr> {
        let value = |at: usize| match unset == Some(at) {
            true => OsStr::new(""),
            false => full[at],
        };
        vec![
            "--earlier-boot".as_ref(),
            "--wc-manifest".as_ref(),
            value(0),
            "--state-dir".as_ref(),
            value(1),
            "--volume".as_ref(),
            value(2),
            "--kind".as_ref(),
            value(3),
        ]
    };
    let slips = [
        "--wc-manifest needs a path",
        "--state-dir needs a path",
        "--volume needs a volume ID",
        "--kind needs ebs, nvme or hdd",
    ];
    for (at, slip) in slips.into_iter().enumerate() {
        let unset = bind(&words(Some(at)));
        let stderr = String::from_utf8_lossy(&unset.stderr);
        assert_eq!(unset.status.code(), Some(2), "{slip}: {stderr}");
        assert!(kept.contains(&2), "{kept:?}");
        assert!(
            stderr.starts_with(&format!("kestrike-bind: {slip}; give --wc-manifest")),
            "{slip}: {stderr}"
        );
        assert!(
            !state.exists(),
            "{slip}: the refused command line had an effect"
        );
    }
    let refused = bind(&words(None));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "{stderr}");
    assert!(kept.contains(&1), "{kept:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_help_or_version_word_behind_a_leading_earlier_boot_exits_2_with_no_answer_and_no_effect() {
    let dir = scratch("unit-answers");
    let state = dir.join("state");
    let manifest = dir.join("absent-manifest");
    let behind = [None, Some("--allow-no-iommu")];
    for (answer, behind) in ["--help", "-h", "--version", "-V"]
        .into_iter()
        .flat_map(|answer| behind.map(|behind| (answer, behind)))
    {
        let mut words: Vec<&OsStr> = vec![
            "--earlier-boot".as_ref(),
            "--wc-manifest".as_ref(),
            manifest.as_os_str(),
            "--state-dir".as_ref(),
            state.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--kind".as_ref(),
            "ebs".as_ref(),
            answer.as_ref(),
        ];
        words.extend(behind.map(OsStr::new));
        let output = bind(&words);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{answer} ahead of {behind:?}: {stderr}"
        );
        assert!(output.stdout.is_empty(), "{answer} printed an answer");
        assert!(
            stderr.starts_with(
                "kestrike-bind: --earlier-boot takes no --help and no --version; give --wc-manifest"
            ),
            "{answer}: {stderr}"
        );
        assert!(!state.exists(), "{answer} created the state directory");
        let answered = bind(&words[1..]);
        assert!(
            !answered.stdout.is_empty(),
            "{answer}: premise: the same words with no leading --earlier-boot answer"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}
