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
        "[--allow-no-iommu] [--earlier-boot] [--state-dir /run/kestrike]",
        "kestrike-bind --release [--state-dir /run/kestrike]",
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
        "a record of another format than this build writes (`Mappings(Version)`, and `Mappings(OtherVersion { record: <n>, build: <m> })` where the record's one `format` line names the format `<n>` and this build reads and writes the format `<m>`), at a release, at a bind with `--earlier-boot` and, for the record of an `--other-state-dir`, at every bind; a record of another instance or of another boot at a release and at a bind with `--earlier-boot` (`Mappings(Instance)`, `Mappings(Boot)`); `EarlierRecord(..)`;",
        "A state directory on a file system that a reboot clears, as a tmpfs is, loses its record with the reboot. A state directory on persistent storage keeps the record through a reboot: the record then names a bind of an earlier boot, and a bind without `--earlier-boot` in that directory refuses with `AlreadyBound`.",
        "A release of such a directory clears the record. Where the record names this instance and a boot ID of the kernel's form other than this boot's, and each device it names stands at its recorded address with PCI IDs the record admits, on its kernel driver, `nvme` for a controller and `ena` for an ENI, which the record names as its original driver, the release removes the record and moves no device: it writes no driver, no override and no network state, leaves the directory's `bind.lock` and `soak-store` in place, prints `cleared the record of the earlier boot <boot>` on standard output and exits 0.",
        "The release takes the state directory's lock, whose taking removes a whole or empty staging file of the directory's records as for every bind and release, and the lock of each recorded device, and refuses a device that the record of an `--other-state-dir` names, as every release does: on a host with other owners, give it their directories as the bind gives them.",
        "A release decides by the record it reads under the state directory's lock: where a bind of this boot has put its record there since the read that showed the record of the earlier boot, the same command restores that record's devices and prints `released`. So keep every other bind, release and client start off the directory from that read until the release has returned.",
        "The state directory's lock refuses ahead of every condition, and a device's lock and another owner's record ahead of the conditions of the devices, each with its own line and with the record kept.",
        "Where the release reaches a condition of the boot ID or of a device and that condition fails, it keeps the record byte for byte and refuses with `Mappings(Boot)`, before any driver write: a boot ID of another form, in the record or as the host reads its own, a record that names another original driver, or a recorded device that is absent, holds other PCI IDs, sits on another driver or on none, as one bound to `vfio-pci` again does, or whose driver link could not be read. For a device, the cause line names it with the PCI IDs and the driver the release read and the original driver the record names.",
        "a release that restores devices applies the running binary's kernel and VFIO checks to the running host against the manifest the mappings file records, and refuses a binding those checks reject with `Wc` before any driver write, keeping the mappings file. A release that clears the record of an earlier boot writes no driver file and runs none of those checks, so it clears under another kernel or other VFIO modules than the record's manifest names.",
        "a bind and a release that restores devices refuse another configuration with `Wc(Interface(\"<symbol>\"))`, and a release that clears the record of an earlier boot reads no configuration.",
        "`AlreadyBound: a mappings record exists in \"<state-dir>\"; the requested bind of volume \"<volume>\" was not performed`",
        "`Request`: an ENI bind names more than 65,535 peers.",
        "of `override`, `unbind`, `bind`, `restore`, `mappings` and `network`",
        "`namespace`, `nsid`, `queue/logical_block_size`, `serial` or `size`, or its PCI function's `driver_override`, is missing or malformed.",
        "the metadata's `mac`, `device-number`, `network-card`, `local-ipv4s` or `subnet-ipv4-cidr-block`, or the device's `addr_assign_type`, `device` or `driver_override`, is missing or malformed.",
        "`local-ipv4s` also stands for a metadata address that is not the interface's one address inside its subnet or that the device does not carry, and `addr_assign_type` for a MAC that is not the device's permanent one.",
        "A bare kind or operating system error names none: `Lock(Kind(PermissionDenied))` stands, among others, for a device lock directory that its group or other users can reach.",
        "A remedy that gives a release command names `--other-state-dir` for each other owner's state directory beside the binding's own `--state-dir`",
        "a symbolic link or behind more links than the kernel follows, a directory, a FIFO, a socket or a device, below an entry that is no directory or named with a trailing separator, opened with a device, an inode or a mount ID that the tool could not read, denied permission at its open, file system type read, `fstat` or read,",
        "`write-combining manifest <file>: Manifest(\"<what>\")`: the manifest could not be opened or read (`file`), stands on a file system type outside the list above (`file system`), grants its group or other users write permission (`mode`), has another owner than root (`owner`), holds a line with no `=` (`line`) or a key other than the four (`key`), holds a `kernel`, `config_sha256` or `patch` line that is absent, repeated, empty or holds a `=`, or holds a `module=` line the parser refuses (`module`).",
        "RB-bind-volume step 3 routes the line of a kept entry, which names the step unless its cause is that the mount of the entry or of its directory could not be read: that line ends at its cause. The line of a failed sweep names no entry and no step.",
        "Behind a bind or a release that took the state directory's lock, the tool prints `owner lock: <report>` on standard error",
        "The lines stand ahead of a refusal's line and also beside a `bound` or `released` line or the line of a release that cleared the record of an earlier boot, and the exit status is the bind's or the release's with them or without.",
        "while another error of its open, file system type read, `fstat` or read prints the failed call and its error as the cause and a manifest on a file system type outside the list prints `Manifest(\"file system\")` alone",
        "A `patch` that ends in a carriage return, which a last line with no line feed behind it can hold, passes the parser and fails the bind at its `mappings` step, before any driver write: the record would not read back as written.",
        "For the state directory, and for every entry on the way to it, the kernel must report a local file system type: tmpfs, ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs.",
        "The manifest must be a regular file on one of those file system types: the tool refuses with `Manifest(\"file system\")` a manifest on another type, and with `Manifest(\"file\")` a path that names a symbolic link, a FIFO, a directory or a device, a manifest whose open, file system type read, `fstat` or read fails, and one that holds more than 1,048,576 bytes.",
        "The state directory's file system must take an unnamed file (`O_TMPFILE`): a bind stages its mappings record in one, and refuses at its `mappings` step, before any driver write, where the file system refuses that open.",
        "A volume owner gives `--state-dir` a 0700 directory outside `/run` and `/var/run`, on ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs: the owner's attach of the volume refuses a state directory on tmpfs and one in `/run` or `/var/run`, the default `/run/kestrike` among them, so a bind there moves the device and the attach then refuses.",
        "`--kind` and `--serial` each need `--volume`.",
        "A bind refuses an ENI that is a port of a bond, bridge or VRF with `master`, and one that another device is stacked on with `upper`.",
        "An IPv4 address of the ENI refuses the bind with `label` under a label other than the ENI's name, as `ens6:1` is, with `scope` at a scope other than `global` or inside 127.0.0.0/8, with `peer` where it names a peer, and with `deprecated` where it is deprecated; an IPv6 address of the ENI other than one link-local address refuses it with `ipv6`.",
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

#[test]
fn the_help_s_build_command_gives_the_build_the_revision_of_the_checkout_s_own_repository_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("build-command");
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
    let (bin, given) = (dir.join("bin"), dir.join("given"));
    fs::create_dir(&bin).unwrap();
    let cargo = bin.join("cargo");
    fs::write(
        &cargo,
        "#!/bin/sh\nprintf '%s' \"$KESTRIKE_SOURCE_REVISION\" > \"$GIVEN\"\n",
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let inherited = std::env::var_os("PATH").unwrap();
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&inherited)))
            .unwrap();
    let tool = |program: &str, args: &[&str], at: &std::path::Path| {
        Command::new(program)
            .env_clear()
            .env("PATH", &path)
            .env("HOME", &dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIVEN", &given)
            .args(args)
            .current_dir(at)
            .output()
            .unwrap()
    };
    let git = |args: &[&str], at: &std::path::Path| {
        let output = tool("git", args, at);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "git {args:?}: {stderr}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let built = |at: &std::path::Path| {
        let [plain, errexit] = ["-c", "-ec"].map(|mode| {
            let _ = fs::remove_file(&given);
            let output = tool("sh", &[mode, command], at);
            (output.status.code(), fs::read_to_string(&given).ok())
        });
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
    assert_ne!(status, Some(0), "a status read that fails ends the command");
    assert_eq!(given, None, "and starts no build");
    let _ = fs::remove_dir_all(&dir);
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
    let usage = "kestrike-bind: choose one action; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu] [--earlier-boot]; or --release; and optionally --state-dir <dir> and --other-state-dir <dir>...; --help prints the usage and requirements";
    let cases: [(&[&str], &str); 5] = [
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
    /// would work on that directory and on no other. The word `build`, which an earlier form of the binder
    /// answered with its set, is an unknown argument as well, with status 2 and no set: a binder that kept the
    /// word beside `format-set` would print one.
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
            "kestrike-bind: format-set takes no argument; give --wc-manifest <file> with --volume <id> [--kind <ebs|nvme|hdd>] [--serial <text>], --eni <id> --peer <ipv4>..., or both, [--allow-no-iommu] [--earlier-boot]; or --release; and optionally --state-dir <dir> and --other-state-dir <dir>...; --help prints the usage and requirements\n"
        );
        let behind = bind(&[named[0], named[1], "--release".as_ref(), word]);
        assert_eq!(behind.status.code(), Some(2));
        assert_eq!(behind.stdout, b"");
        assert!(
            String::from_utf8_lossy(&behind.stderr).contains("unknown argument format-set"),
            "{behind:?}"
        );
        assert!(!state.exists(), "a refused command line made {state:?}");
        let retired = bind(&["build".as_ref()]);
        assert_eq!(retired.status.code(), Some(2));
        assert_eq!(retired.stdout, b"");
        assert!(
            String::from_utf8_lossy(&retired.stderr)
                .starts_with("kestrike-bind: unknown argument build; "),
            "{retired:?}"
        );
        let _ = fs::remove_dir_all(&dir);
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
/// volume or an ENI but no manifest, a release with a volume, an ENI, a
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
            "vol-0123456789abcdef0".as_ref(),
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
/// whose state directory names bytes that are not UTF-8, and a bind whose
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
    assert!(!kept.contains(&1), "{kept:?}");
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
