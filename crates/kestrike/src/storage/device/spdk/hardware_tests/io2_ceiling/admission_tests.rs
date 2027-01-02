//! The refusals of a characterization's admission. The class is refused through the admission itself. The probe, the node, the volume's size, a binding on record and the owner lock stand behind the admission's refusal of a caller that is not root in the host's PID namespace, so each is entered through the part the admission calls for it. The node, the size and the binding stand behind the probe of a real volume as well, so no case without a device reaches them through the admission, whatever user runs it.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::cell::binding::{
    self, BOOT, Host, INSTANCE, OwnerLock, Recorded, Resolved, controller_of,
};
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::Reads;
use super::super::cell::record::Binding;
use super::super::cell::tools::children_awaited;
use super::super::io2::measure::AdmittedDir;
use super::super::io2::tenure_tests::{Dir, names};
use super::admission::admission;
use super::alone::{alone, held_alone_by};
use super::cell_form::{refused, serial_named, supplied};
use super::driver::characterized;
use super::fio::{fio_named, fio_of, fio_placed};
use super::held::{guarded_lock_beside, unmarked};
use super::node::{
    host_class, node_held, node_kept, node_of, node_opened, serial_admitted, serial_shown,
    volume_admitted,
};
use super::pinned::regular_opened;
use super::probe::probed;
use super::reserved::{serial_reader, unlocked};
use crate::storage::CpuSet;

/// A workload that the cell's input check admits, of one weighted class of one block.
const WORKLOAD: &str = r#"{"kind":"made","inputs":[],
"sizes":{"object_bytes":[4096],"metadata_bytes":[64],"weights":[1],"large_object_bytes":4096,
"volume_gib":1,"population_objects":8,"keys":"uniform"},
"rates":{"concurrency":2,"requests_per_second":3,"miss_share":0.25,"raw_flush":false},
"durations":{"steady_s":2,"saturation_s":1,"restart_span_s":3,"refill_cap_s":60},"seeds":[6,5]}"#;

/// The variables of a run of the class `class` whose state directory, `state` below `dir`, does not stand, with no variable of fio's program.
pub(super) fn variables(dir: &Path, class: &str) -> HashMap<String, OsString> {
    use std::os::unix::fs::PermissionsExt;
    let (workload, tools) = (dir.join("workload.json"), dir.join("tools"));
    std::fs::write(&workload, WORKLOAD).unwrap();
    // The input check seals a copy of the tools and reads its ELF magic. The admission starts no tool.
    std::fs::write(&tools, b"\x7fELF").unwrap();
    std::fs::set_permissions(&tools, PermissionsExt::from_mode(0o755)).unwrap();
    let pairs: [(&str, OsString); 13] = [
        ("RUN", "made-run-1".into()),
        ("CYCLE", "0".into()),
        ("DEVICE", "/dev/nvme1n1".into()),
        ("BYTES", "1073741824".into()),
        ("STATE", dir.join("state").into()),
        ("LIMIT_S", "600".into()),
        ("WC_MANIFEST", dir.join("wc.json").into()),
        ("WORKLOAD", workload.into()),
        ("SEED", "6".into()),
        ("COMMIT", "0123456789abcdef0123456789abcdef01234567".into()),
        ("TOOLS", tools.into()),
        ("TOP", dir.join("top").into()),
        ("CLASS", class.into()),
    ];
    let named = |(name, value)| (format!("KESTRIKE_CELL_{name}"), value);
    pairs.into_iter().map(named).collect()
}

/// `run` on a thread that may use the caller's two lowest permitted CPUs alone. The input check refuses a pair of its thread's CPUs above the driver's lcore bound.
fn on_low_cpus(run: impl FnOnce() + Send) {
    let bound = usize::try_from(spdk_sys::RTE_MAX_LCORE).unwrap();
    let permitted = CpuSet::current().unwrap();
    let low: Vec<usize> = (permitted.cpus().filter(|&cpu| cpu < bound))
        .take(2)
        .collect();
    assert_eq!(low.len(), 2, "premise: two CPUs below the bound {bound}");
    std::thread::scope(|scope| {
        let masked = move || {
            CpuSet::from_cpus(&low).unwrap().apply_current().unwrap();
            run();
        };
        if let Err(panic) = scope.spawn(masked).join() {
            std::panic::resume_unwind(panic);
        }
    });
}

/// The admission refuses each class of the cache that takes no targets file, by the class's variable, with a program for fio named in the form its variable takes and ahead of fio's refusal with none. Under the class `characterization` and with no such program, the same variables pass that check and the next refusal they reach is fio's, so no other variable gave the class's refusal. With that program and no serial named the next refusal is the serial's. The driver's entry gives a refusal of its admission the exit 2. The state directory is made at neither end. The admission sets the process's dispositions of two signals, so the case runs in a child of its own.
#[test]
fn a_class_of_the_cache_is_refused_by_the_admission_ahead_of_the_state_directory() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::admission_tests::",
        "a_class_of_the_cache_is_refused_by_the_admission_ahead_of_the_state_directory",
    );
    // A child of a process that ignores `SIGCHLD` leaves no status to collect.
    assert_eq!(children_awaited(), Ok(()));
    let refusals = || {
        let class = "KESTRIKE_CELL_CLASS: this entry characterizes the raw volume, under the class characterization alone";
        // The start commit's cell states an unset variable by its name alone.
        let fio = "KESTRIKE_CELL_FIO";
        for (given, program, refusal) in [
            ("baseline", true, class),
            ("baseline", false, class),
            ("noise", true, class),
            ("noise", false, class),
            ("characterization", false, fio),
            (
                "characterization",
                true,
                "KESTRIKE_CELL_ADMITTED_SERIAL: this entry writes the volume, so it takes none whose serial the caller does not name",
            ),
        ] {
            let dir = Dir::new();
            let mut variables = variables(dir.path(), given);
            if program {
                let program = dir.path().join("tools");
                variables.insert("KESTRIKE_CELL_FIO".to_owned(), program.into());
            }
            let var = |name: &str| variables.get(name).cloned();
            let refused = admission(&var).map(drop).expect_err(given);
            assert!(refused.starts_with(refusal), "{given}: {refused}");
            if given == "characterization" {
                assert_eq!(
                    characterized(&[("made", "raw-write-p99")], &var),
                    2,
                    "{given}"
                );
            }
            assert_eq!(names(dir.path()), ["tools", "workload.json"], "{given}");
        }
    };
    crate::exact_child::run(id, Duration::from_secs(60), || on_low_cpus(refusals));
}

/// The admission refuses a tools file that its group or others can write, or that stands in a directory they can write, by the tools' variable and ahead of the seal. With neither right the next refusal is fio's.
#[test]
fn a_tools_file_that_others_can_change_is_refused_by_the_tools_variable() {
    use std::os::unix::fs::PermissionsExt;
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::admission_tests::",
        "a_tools_file_that_others_can_change_is_refused_by_the_tools_variable",
    );
    assert_eq!(children_awaited(), Ok(()));
    let refusals = || {
        let dir = Dir::new();
        let mut variables = variables(dir.path(), "characterization");
        let above = dir.path().join("above");
        std::fs::create_dir(&above).unwrap();
        let tools = above.join("tools");
        std::fs::rename(dir.path().join("tools"), &tools).unwrap();
        variables.insert("KESTRIKE_CELL_TOOLS".to_owned(), tools.clone().into());
        for (directory, file, refusal) in [
            (0o755, 0o775, "KESTRIKE_CELL_TOOLS: "),
            (0o755, 0o757, "KESTRIKE_CELL_TOOLS: "),
            (0o775, 0o755, "KESTRIKE_CELL_TOOLS: "),
            (0o755, 0o755, "KESTRIKE_CELL_FIO"),
        ] {
            for (path, mode) in [(&above, directory), (&tools, file)] {
                std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
            }
            let refused = admission(&|name| variables.get(name).cloned()).map(drop);
            let refused = refused.expect_err("a run with no fio");
            assert!(refused.starts_with(refusal), "{directory:o}: {refused}");
        }
    };
    crate::exact_child::run(id, Duration::from_secs(60), || on_low_cpus(refusals));
}

/// A volume is refused by the bytes' variable where it holds the span and less than one block of 4,096 bytes behind it, and is taken with that block.
#[test]
fn a_volume_with_no_block_behind_the_span_is_refused_by_the_bytes_variable() {
    let span = 1 << 30;
    let sized = |size| volume_admitted((Binding::Bind, size), span);
    assert_eq!(sized(1_073_745_920), Ok(()));
    let short = "KESTRIKE_CELL_BYTES: 1073741824: at least 4096 bytes below the device's size, 1073745919 bytes";
    assert_eq!(sized(1_073_745_919), Err(short.to_owned()));
}

/// A volume with a binding on record is refused by the device's variable at each step that the probe gives for one, where the volume has room behind the span and where it has none: the binding is refused ahead of the size.
#[test]
fn a_volume_with_a_binding_on_record_is_refused_by_the_device_s_variable() {
    let refusal = "KESTRIKE_CELL_DEVICE: the state directory records a binding of the volume, and this entry runs on the kernel node of a volume with none on record";
    let span = 1 << 30;
    for size in [span, span + 4096] {
        for step in [Binding::Reuse, Binding::RemoveThenBind, Binding::Refuse] {
            let refused = volume_admitted((step, size), span);
            assert_eq!(refused, Err(refusal.to_owned()), "{step:?}, {size} bytes");
        }
    }
}

/// A volume whose serial is another than the one the caller names in `KESTRIKE_CELL_ADMITTED_SERIAL` is refused by the device's variable. The named volume is taken. The serial is the one that the variable gave first: a second answer of none drops nothing.
#[test]
fn a_volume_that_the_caller_did_not_name_is_refused_by_the_device_s_variable() {
    let probed = "vol0123456789abcdef";
    let named = |serial: &str| serial_admitted(OsStr::new(serial), probed);
    assert_eq!(named(probed), Ok(()));
    let refusal = r#"KESTRIKE_CELL_DEVICE: the volume's serial reads "vol0123456789abcdef", and KESTRIKE_CELL_ADMITTED_SERIAL names another"#;
    for other in ["vol0123456789abcde0", "vol0123456789abcdef0", ""] {
        assert_eq!(named(other), Err(refusal.to_owned()), "{other:?}");
    }
    let dir = Dir::new();
    let variables = variables(dir.path(), "characterization");
    let asked = std::cell::Cell::new(false);
    let once = |name: &str| match name {
        "KESTRIKE_CELL_ADMITTED_SERIAL" => {
            (!asked.replace(true)).then(|| "vol0123456789abcde0".into())
        }
        _ => variables.get(name).cloned(),
    };
    // The driver reads the variable once and serves that answer to the input check, so the caller's second answer reaches neither.
    let kept = serial_named(&once).unwrap().expect("the first answer");
    let served = serial_reader(&once, Some(&kept));
    let again = served("KESTRIKE_CELL_ADMITTED_SERIAL");
    assert_eq!(again, Some(OsString::from(&kept)), "the one read");
    Inputs::read(&served).unwrap();
    let refused = serial_admitted(OsStr::new(&kept), probed);
    assert_eq!(refused, Err(refusal.to_owned()), "the first answer");
}

/// The serial that the caller names is 1 to 20 printable ASCII characters with no space and no `=`, and an unset variable names none. A value of another form is refused by the variable's name. In this tree the read is the kind's own. In the start commit's tree the start form states the rule, and no other case holds it to these bounds there.
#[test]
fn a_serial_of_another_form_is_refused_by_its_variable() {
    use std::os::unix::ffi::OsStrExt;
    let read = |value: Option<&[u8]>| {
        serial_named(&|name| {
            assert_eq!(name, "KESTRIKE_CELL_ADMITTED_SERIAL");
            value.map(|value| OsStr::from_bytes(value).to_owned())
        })
    };
    assert_eq!(read(None), Ok(None));
    for serial in ["v", "!~", "vol0123456789abcdef0"] {
        let named = read(Some(serial.as_bytes()));
        assert_eq!(named, Ok(Some(serial.to_owned())));
    }
    let others: [&[u8]; 8] = [
        b"",
        b"vol0123456789abcdef01",
        b"vol 0123",
        b"vol=0123",
        b"vol\t0123",
        b"vol\x7f",
        b"vol\xc3\xa9",
        b"vol\xff",
    ];
    for value in others {
        let refused = read(Some(value)).expect_err("a value of another form");
        let named = refused.starts_with("KESTRIKE_CELL_ADMITTED_SERIAL: ");
        assert!(named, "{value:?}: {refused}");
    }
}

/// The node is taken where one open of it gives a block device of the number that the kernel shows under the volume's name and with the probe's serial. It is refused by the device's variable where that open gives no block device, another number or nothing, where the number shows another serial or the same one behind a space, and where a regular file stands at the name. The open itself reads a node's own number and type, here a character device's.
#[test]
fn a_node_that_is_not_the_probed_volume_is_refused_by_the_device_s_variable() {
    let root = Dir::new();
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let serial = "vol0123456789abcdef";
    let shown = |entry: &str, text: String| {
        let entry = root.path().join("sys").join(entry);
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        std::fs::write(entry, text).unwrap();
    };
    shown("block/nvme1n1/dev", "259:1\n".to_owned());
    shown("dev/block/259:1/device/serial", format!("{serial} \n"));
    shown("dev/block/259:2/device/serial", format!("{serial} \n"));
    let node = root.path().join("dev/nvme1n1");
    let (number, other) = (libc::makedev(259, 1), libc::makedev(259, 2));
    let checked = |given| {
        let open = |path: &Path| {
            assert_eq!(path, node, "the node that fio-run is handed");
            given
        };
        node_of(&host, (serial, "nvme1n1"), &open)
    };
    let refused = Err("KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read".to_owned());
    assert_eq!(checked(Some((number, true))), Ok(number));
    assert_eq!(checked(Some((number, false))), refused, "no block device");
    assert_eq!(checked(Some((other, true))), refused, "another number");
    assert_eq!(checked(None), refused, "a name that does not open");
    for text in ["vol0000000000000000\n".to_owned(), format!(" {serial}\n")] {
        shown("dev/block/259:1/device/serial", text.clone());
        assert_eq!(checked(Some((number, true))), refused, "{text:?}");
    }
    std::fs::create_dir_all(node.parent().unwrap()).unwrap();
    std::fs::write(&node, "").unwrap();
    let opened = node_of(&host, (serial, "nvme1n1"), &node_opened);
    assert_eq!(opened, refused, "a regular file at the name");
    let null = node_opened(Path::new("/dev/null"));
    assert_eq!(null, Some((libc::makedev(1, 3), false)));
}

/// The node's type and number are read with no open for data. A file that gives its owner no permission and a link that leads nowhere are each read as the entry that stands at the name, no block device. An open for data of the first is refused to a caller other than root, and one of the second to every caller. The read of a file that every caller can open shows no such open to the kernel's watch, so the case holds for root as well.
#[test]
fn a_node_is_read_with_no_open_for_data() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new();
    let at = |name: &str| dir.path().join(name);
    std::fs::write(at("closed"), "").unwrap();
    std::fs::set_permissions(at("closed"), PermissionsExt::from_mode(0o000)).unwrap();
    std::os::unix::fs::symlink(at("absent"), at("link")).unwrap();
    assert_eq!(node_opened(&at("closed")), Some((0, false)));
    assert_eq!(node_opened(&at("link")), Some((0, false)));
    assert_eq!(node_opened(&at("absent")), None);
    std::fs::write(at("plain"), "").unwrap();
    let mut read = None;
    let opened = data_opened(&at("plain"), || read = node_opened(&at("plain")));
    assert_eq!((read, opened), (Some((0, false)), false));
}

/// Whether an open for data of the entry at `path` is seen while `act` runs. It is stated here since the start commit shows this module no such watch.
fn data_opened(path: &Path, act: impl FnOnce()) -> bool {
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `inotify_init1` takes flags alone.
    let made = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(made >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: a nonnegative result is an open descriptor that nothing else owns.
    let mut watch = unsafe { std::fs::File::from_raw_fd(made) };
    // SAFETY: `name` ends in NUL and outlives the call, and `watch` is an open inotify descriptor.
    let added = unsafe { libc::inotify_add_watch(watch.as_raw_fd(), name.as_ptr(), libc::IN_OPEN) };
    assert!(added >= 0, "{}", std::io::Error::last_os_error());
    act();
    let (mut records, mut opened) = ([0u8; 4096], false);
    loop {
        let read = match watch.read(&mut records) {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return opened,
            read => read.expect("the watch's read"),
        };
        let mut at = 0;
        // A record is a header of 16 bytes, whose second word is the mask and whose last is the length of the name behind it.
        while at < read {
            let word = |from: usize| {
                let bytes = records[at + from..at + from + 4].try_into();
                u32::from_ne_bytes(bytes.unwrap())
            };
            assert_eq!(word(4) & libc::IN_Q_OVERFLOW, 0, "the watch lost a record");
            opened |= word(4) & libc::IN_OPEN != 0;
            at += 16 + word(12) as usize;
        }
    }
}

/// The admission holds the node open from its check to the run's end, and the serial it states is the one that the kernel shows under the number of the node it then holds. The number can pass to another volume between the check and the open, and the kernel gives it to no other device behind the open. So a volume that took the number by then is refused, and so are an open that gives another number, no block device or nothing. A node that fails the check is not opened at all.
#[test]
fn a_number_that_passes_to_another_volume_ahead_of_the_hold_is_refused() {
    let root = Dir::new();
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let (serial, other) = ("vol0123456789abcdef", "vol0000000000000000");
    let shown = |entry: &str, text: &str| {
        let entry = root.path().join("sys").join(entry);
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        std::fs::write(entry, text).unwrap();
    };
    shown("block/nvme1n1/dev", "259:1\n");
    shown("dev/block/259:2/device/serial", &format!("{serial} \n"));
    let node = root.path().join("dev/nvme1n1");
    let (number, second) = (libc::makedev(259, 1), libc::makedev(259, 2));
    let opened = std::cell::Cell::new(false);
    // The serial under the number at the check and at the open, and what the open gives.
    let held = |[checked, behind]: [&str; 2], gives: Option<(u64, bool)>| {
        let under = |serial: &str| {
            shown("dev/block/259:1/device/serial", &format!("{serial} \n"));
        };
        under(checked);
        opened.set(false);
        let open = |path: &Path, admits: &dyn Fn((u64, bool)) -> bool| {
            assert_eq!(path, node, "the node at the device's name");
            if !admits((number, true)) {
                return None;
            }
            opened.set(true);
            under(behind);
            Some((std::fs::File::open(root.path()).unwrap(), gives?))
        };
        node_held(&host, (serial, "nvme1n1"), &open).map(|held| (held.serial, held.rdev))
    };
    let own = Some((number, true));
    let taken = held([serial, serial], own);
    assert_eq!(taken, Ok(("vol0123456789abcdef".to_owned(), number)));
    let refused = Err("KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read".to_owned());
    assert_eq!(held([serial, other], own), refused, "a number that passed");
    for gives in [Some((second, true)), Some((number, false)), None] {
        assert_eq!(held([serial, serial], gives), refused, "{gives:?}");
        assert!(opened.get(), "premise: the check took the node");
    }
    assert_eq!(held([other, serial], own), refused, "another volume");
    assert!(!opened.get(), "an open of a node that the check refused");
}

/// A node is opened for data only behind a check of its number and its type on a pin, and through that pin: an entry that takes the name behind the check is not the one that is opened. The entries of the case are regular files, whose number reads 0.
#[test]
fn a_node_is_opened_for_data_through_the_pin_that_was_checked() {
    let dir = Dir::new();
    let (path, other) = (dir.path().join("node"), dir.path().join("other"));
    std::fs::write(&path, "checked").unwrap();
    let mut given = None;
    let refusing = |node| {
        assert_eq!(node, (0, false));
        false
    };
    let opened = data_opened(&path, || {
        given = Some(node_kept(&path, &refusing).is_none())
    });
    assert_eq!((given, opened), (Some(true), false), "a refused entry");
    std::fs::write(&other, "behind").unwrap();
    let replacing = |_| std::fs::rename(&other, &path).is_ok();
    let (file, node) = node_kept(&path, &replacing).expect("the entry");
    assert_eq!(std::io::read_to_string(file).unwrap(), "checked");
    assert_eq!(node, (0, false));
    let behind = std::fs::read_to_string(&path).unwrap();
    assert_eq!(behind, "behind", "premise: the name leads elsewhere");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(node_kept(&link, &|node| node == (0, true)).is_none());
}

/// The host's class is what the kernel shows as the machine's product name, which is the instance type on the provider's hosts, and nothing where it shows none.
#[test]
fn the_host_s_class_is_the_product_name_that_the_kernel_shows() {
    let root = Dir::new();
    assert_eq!(host_class(root.path()), None);
    let shown = root.path().join("devices/virtual/dmi/id");
    std::fs::create_dir_all(&shown).unwrap();
    std::fs::write(shown.join("product_name"), "made.metal\n").unwrap();
    assert_eq!(host_class(root.path()).as_deref(), Some("made.metal"));
}

/// The read of an attribute takes a regular file of at most 4,096 bytes in UTF-8 on the mount of its root alone, with no link followed at the name, and a root that is a directory and, where it is its mount's root, of sysfs. An entry of another type is refused with no open for data.
#[test]
fn an_attribute_is_read_in_a_bounded_regular_file_on_its_root_s_mount_alone() {
    let (sys, shown) = (
        Path::new("/sys"),
        Path::new("/sys/devices/system/cpu/possible"),
    );
    let (proc, version) = (Path::new("/proc"), Path::new("/proc/version"));
    let text = std::fs::read_to_string(shown).expect("premise: sysfs");
    let read = serial_shown(sys, shown);
    assert_eq!(read.as_deref(), text.strip_suffix('\n'));
    assert_eq!(serial_shown(sys, version), None, "another mount");
    assert_eq!(serial_shown(proc, version), None, "a root of no sysfs");
    let root = Dir::new();
    let at = |name: &str| root.path().join(name);
    std::fs::create_dir(at("dir")).unwrap();
    std::fs::write(at("whole"), "a".repeat(4095) + "\n").unwrap();
    std::fs::write(at("long"), "a".repeat(4096) + "\n").unwrap();
    std::fs::write(at("bytes"), [0xff, b'\n']).unwrap();
    std::os::unix::fs::symlink(at("whole"), at("link")).unwrap();
    let read = |name: &str| serial_shown(root.path(), &at(name));
    assert_eq!(read("whole"), Some("a".repeat(4095)));
    for refused in ["long", "bytes", "link", "dir", "absent"] {
        assert_eq!(read(refused), None, "{refused}");
    }
    let whole = at("whole");
    assert_eq!(serial_shown(&whole, &whole), None, "a file as the root");
    assert!(!data_opened(&at("dir"), || drop(read("dir"))));
    assert!(data_opened(&whole, || drop(read("whole"))), "premise");
}

/// The read of an attribute keeps the root it was given open while it opens the attribute, so the root's mount keeps its ID until the two are compared. The path of the case leads through the descriptor that the read opens the root by, and resolves only while that descriptor is open. The case runs in a child of its own, where no other thread takes the descriptor's number.
#[test]
fn an_attribute_is_opened_with_its_root_held_open() {
    use std::os::fd::AsRawFd;
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::admission_tests::",
        "an_attribute_is_opened_with_its_root_held_open",
    );
    // A child of a process that ignores `SIGCHLD` leaves no status to collect.
    assert_eq!(children_awaited(), Ok(()));
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let root = Dir::new();
        std::fs::write(root.path().join("serial"), "vol0123456789abcdef \n").unwrap();
        // An open takes the lowest free number, so the read's first open takes the one freed here.
        let next = std::fs::File::open(root.path()).unwrap().as_raw_fd();
        let through = format!("/proc/self/fd/{next}/serial");
        let shown = serial_shown(root.path(), Path::new(&through));
        assert_eq!(shown.as_deref(), Some("vol0123456789abcdef"));
    });
}

/// A host whose resolver finds no controller and names the serial it was asked for. What the state directory records is read as the cell reads it.
struct Unresolved(Host);

impl Reads for Unresolved {
    fn host(&self) -> &Host {
        &self.0
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        binding::held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Err(format!("none of {serial}"))
    }
}

/// The inputs that the variables of a run of the class `characterization` give.
fn given(dir: &Path) -> Inputs {
    let variables = variables(dir, "characterization");
    Inputs::read(&|name| variables.get(name).cloned()).unwrap()
}

/// The admission's probe reads the volume's serial with the root of sysfs held open, and asks the resolver for that serial. The volume's entry in the case leads through the descriptor that the read opens the root by, so a reader that closes the root ahead of the attribute finds no serial. A stop mark of this boot refuses the probe with nothing asked of the resolver. The case runs in a child of its own, where no other thread takes the descriptor's number.
#[test]
fn the_probe_reads_the_serial_with_the_root_of_sysfs_held_open() {
    use std::os::fd::AsRawFd;
    let id = concat!(
        "storage::device::spdk::hardware_tests::io2_ceiling::admission_tests::",
        "the_probe_reads_the_serial_with_the_root_of_sysfs_held_open",
    );
    // A child of a process that ignores `SIGCHLD` leaves no status to collect.
    assert_eq!(children_awaited(), Ok(()));
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let (root, state) = (Dir::new(), Dir::new());
        let volume = Unresolved(Host::rooted(root.path(), INSTANCE, BOOT));
        let inputs = given(root.path());
        let lock = OwnerLock::acquire(state.path()).unwrap();
        let (sys, entry) = (volume.0.sys(), volume.0.sys().join("block/nvme1n1"));
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::write(sys.join("serial"), "vol0123456789abcdef \n").unwrap();
        // An open takes the lowest free number, so the read's first open takes the one freed here.
        let next = std::fs::File::open(sys).unwrap().as_raw_fd();
        let through = format!("/proc/self/fd/{next}");
        std::os::unix::fs::symlink(through, entry.join("device")).unwrap();
        let named = OsStr::new("vol0123456789abcdef");
        let read = || probed(&inputs.base(), named, &volume, &lock).map(drop);
        let asked = "KESTRIKE_CELL_DEVICE: the controller: none of vol0123456789abcdef";
        assert_eq!(read(), Err(asked.to_owned()));
        std::fs::write(state.path().join("cell-unstopped"), BOOT).unwrap();
        let marked = "KESTRIKE_CELL_DEVICE: a driver's stop was unproven in this boot: reboot the host before the next bind";
        assert_eq!(read(), Err(marked.to_owned()));
    });
}

/// A volume that a mappings record of this boot names ends in the refusal of a binding on record, also where the caller names another volume's serial: no serial was read from the device, and the refusal names none. The host of the case shows no block device, so a probe that read the block listing first would refuse in other words.
#[test]
fn a_volume_that_a_record_of_this_boot_names_is_refused_by_its_binding() {
    let _live = crate::bind::fixture::Live::enter();
    let (root, state) = (Dir::new(), Dir::new());
    let record = crate::bind::mappings_tests::sample(None);
    let volume = Unresolved(Host::rooted(root.path(), &record.instance, &record.boot));
    let lock = OwnerLock::acquire(state.path()).unwrap();
    record.write(&state.path().join("mappings")).unwrap();
    let inputs = given(root.path());
    let refusal = "KESTRIKE_CELL_DEVICE: the state directory records a binding of the volume, and this entry runs on the kernel node of a volume with none on record";
    for named in ["vol0123456789abcdef0", "vol0123456789abcdef1"] {
        let read = probed(&inputs.base(), OsStr::new(named), &volume, &lock).map(drop);
        assert_eq!(read, Err(refusal.to_owned()), "{named}");
    }
}

/// A host whose resolver finds the controller it holds, whatever serial it is asked for. What the state directory records is read as the cell reads it.
struct Found(Host, Resolved);

impl Reads for Found {
    fn host(&self) -> &Host {
        &self.0
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        binding::held(lock, pair)
    }

    fn resolved(&self, _: &str) -> Result<Resolved, String> {
        Ok(self.1.clone())
    }
}

/// A volume that the probe finds, with no record in the state directory, is handed on with the serial that the kernel shows and the controller's size, where the caller names that serial and the span has one block behind it. It is refused by the device's variable where the caller names another serial, and by the bytes' variable where the volume is one byte short of that block. Each other case on the probe's path ends ahead of these two comparisons, so a probe that left one out would pass them all.
#[test]
fn a_volume_that_the_probe_finds_is_held_to_the_span_and_to_the_serial_the_caller_names() {
    let _live = crate::bind::fixture::Live::enter();
    let (root, state, apart) = (Dir::new(), Dir::new(), Dir::new());
    // A controller is made from a record, which stands here in a directory that the probe does not read.
    let record = crate::bind::mappings_tests::sample(None);
    record.write(&apart.path().join("mappings")).unwrap();
    let recorded = {
        let lock = OwnerLock::acquire(apart.path()).unwrap();
        let held = binding::held(&lock, (&record.instance, &record.boot));
        held.unwrap().expect("the record").0
    };
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let shown = host.sys().join("block/nvme1n1/device/serial");
    std::fs::create_dir_all(shown.parent().unwrap()).unwrap();
    std::fs::write(&shown, "vol0123456789abcdef \n").unwrap();
    let inputs = given(root.path());
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let read = |named: &str, size: u64| {
        let volume = Found(host.clone(), controller_of(&recorded, (1, size)));
        let device = probed(&inputs.base(), OsStr::new(named), &volume, &lock);
        device.map(|device| (device.serial, device.size, device.step))
    };
    let found = (
        "vol0123456789abcdef".to_owned(),
        1_073_745_920,
        Binding::Bind,
    );
    assert_eq!(read("vol0123456789abcdef", 1_073_745_920), Ok(found));
    let another = r#"KESTRIKE_CELL_DEVICE: the volume's serial reads "vol0123456789abcdef", and KESTRIKE_CELL_ADMITTED_SERIAL names another"#;
    let named = "vol0123456789abcde0";
    assert_eq!(read(named, 1_073_745_920), Err(another.to_owned()));
    let short = "KESTRIKE_CELL_BYTES: 1073741824: at least 4096 bytes below the device's size, 1073745919 bytes";
    let named = "vol0123456789abcdef";
    assert_eq!(read(named, 1_073_745_919), Err(short.to_owned()));
}

/// With no mappings record, an entry at the discarded record's name refuses the probe and stands as it was. With none there the probe goes on to the serial, which the host of the case does not show. The start commit's cell knows no discarded record, so the case fails in that commit's tree.
#[test]
fn a_discarded_record_refuses_the_probe_and_stands() {
    let _live = crate::bind::fixture::Live::enter();
    let (root, state) = (Dir::new(), Dir::new());
    let volume = Unresolved(Host::rooted(root.path(), INSTANCE, BOOT));
    let inputs = given(root.path());
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let named = OsStr::new("vol0123456789abcdef");
    let read = || probed(&inputs.base(), named, &volume, &lock).map(drop);
    let unread = "KESTRIKE_CELL_DEVICE: the serial is unreadable";
    assert_eq!(read(), Err(unread.to_owned()));
    let discarded = state.path().join("cell-discard");
    std::fs::write(&discarded, "").unwrap();
    let refused = read().expect_err("a discarded record");
    let held =
        "KESTRIKE_CELL_DEVICE: the mappings file: no file, and cell-discard holds an entry: ";
    assert!(refused.starts_with(held), "{refused}");
    assert_eq!(std::fs::read(&discarded).unwrap(), b"");
}

/// The rule that a program of fio's breaks where its file is not taken.
const PROGRAM: &str = "a regular file with an execute bit of at most 268435456 bytes that root or the command's user owns, that neither its group nor others can write and that the command reads";

/// What the admission reads of the program at `path`, with a state directory that the path stands apart from and a limit that does not pass.
fn program(path: &Path) -> Result<(PathBuf, String), String> {
    let spelled = path.as_os_str().as_encoded_bytes();
    assert!(
        !spelled.contains(&b'='),
        "premise: a scratch path with no ="
    );
    let state = Dir::new();
    let named = |_: &str| Some(path.as_os_str().to_owned());
    fio_of(&named, state.path(), (&mut || Some(0), 1))
}

/// The entry at fio's path is held to a regular file ahead of its open for data, so no device's driver runs for a path that is then refused. The refused entry of the case is a directory, which an open for data takes. The read of a program shows that the watch tells such an open.
#[test]
fn an_entry_that_is_no_regular_file_is_refused_as_fio_s_program_unopened() {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let dir = Dir::new();
    let (other, file) = (dir.path().join("other"), dir.path().join("fio"));
    std::fs::create_dir(&other).unwrap();
    std::fs::set_permissions(&other, PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(&file, b"\x7fELF").unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
    let mut pinning = std::fs::OpenOptions::new();
    pinning.read(true).custom_flags(libc::O_PATH);
    let told = data_opened(&other, || drop(pinning.open(&other).unwrap()));
    assert!(
        !told,
        "premise: the kernel's watch tells a pin from an open"
    );
    let mut read = None;
    let opened = data_opened(&other, || read = Some(program(&other)));
    let refusal = refused("FIO", &other.display().to_string(), PROGRAM);
    assert_eq!(read, Some(Err(refusal)));
    assert!(!opened, "an open for data ahead of the refusal");
    let opened = data_opened(&file, || read = Some(program(&file)));
    assert!(opened && read.is_some_and(|read| read.is_ok()), "premise");
}

/// The run starts fio's program as root, so the program is taken only where root or the command's user owns it, neither its group nor others can write it and it has an execute bit, and is refused by fio's variable otherwise. No case makes a file of another account, so the owners are asked of the rule itself.
#[test]
fn a_program_that_another_account_can_supply_is_refused_as_fio_s() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new();
    let file = dir.path().join("fio");
    std::fs::write(&file, b"\x7fELF").unwrap();
    // The SHA-256 of the four bytes.
    let digest = "3bdbb4fe8397cd2b842430b39ccff01a8663c751945ef5e9a09e267fb8b1d359";
    for (mode, broken) in [
        (0o755, None),
        (0o775, Some(ALONE)),
        (0o757, Some(ALONE)),
        (0o644, Some(PROGRAM)),
    ] {
        std::fs::set_permissions(&file, PermissionsExt::from_mode(mode)).unwrap();
        let expected = match broken {
            None => Ok((file.clone(), digest.to_owned())),
            Some(rule) => Err(refused("FIO", &file.display().to_string(), rule)),
        };
        assert_eq!(program(&file), expected, "{mode:o}");
    }
    let (root, caller, other) = (0, 1000, 1001);
    assert!(supplied(root, 0o755, caller) && supplied(caller, 0o755, caller));
    assert!(!supplied(other, 0o755, caller) && !supplied(other, 0o755, root));
}

/// The rule that the path of a program breaks where another account can change what it leads to.
const ALONE: &str = "a path in its resolved form on which root and the command's user alone can put another entry or change what it names, each level on a local file system under no ID mapping";

/// `fio-run` opens the path of fio's program again, so a path is taken only where root and the command's user alone can put another entry on it. A directory that its group or others can write refuses the paths below it, at the level above the program and at a higher one, and one with the sticky bit does not while the user owns the entry. A path through a link or a `..` is refused whatever it leads to. No case makes an entry of another account.
#[test]
fn a_path_on_which_another_account_can_put_a_program_is_refused_as_fio_s() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new();
    let mode = |path: &Path, mode| {
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    };
    let shared = dir.path().join("shared");
    let inner = shared.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    mode(&inner, 0o755);
    let (near, far) = (shared.join("fio"), inner.join("fio"));
    for path in [&near, &far] {
        std::fs::write(path, b"\x7fELF").unwrap();
        mode(path, 0o755);
    }
    let link = dir.path().join("link");
    std::os::unix::fs::symlink("shared/fio", &link).unwrap();
    let up = inner.join("../fio");
    for (bits, safe) in [
        (0o755, true),
        (0o775, false),
        (0o757, false),
        (0o1777, true),
    ] {
        mode(&shared, bits);
        for (path, plain) in [(&near, true), (&far, true), (&link, false), (&up, false)] {
            let expected = match safe && plain {
                true => Ok(path.clone()),
                false => Err(refused("FIO", &path.display().to_string(), ALONE)),
            };
            let given = program(path).map(|(path, _)| path);
            assert_eq!(given, expected, "{bits:o}");
        }
    }
}

/// An owner and a mode count only on a mount whose owners are the kernel's: a path is refused where the mount list names a served file system or an ID mapping for its levels, or no row, and where the list is not read. The same path passes under the list as it stands, whose rows the case changes one field at a time.
#[test]
fn a_path_on_a_mount_that_states_other_owners_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new();
    let file = dir.path().join("fio");
    std::fs::write(&file, b"\x7fELF").unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
    let list = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
    let held = |list: &str| held_alone_by("TOOLS", &file, Ok(list.as_bytes().to_vec()));
    assert_eq!(held(&list), Ok(()));
    let changed = |change: &dyn Fn(&str, &str) -> String| -> String {
        let rows = list.lines().map(|row| {
            let (ahead, behind) = row.split_once(" - ").expect("a row");
            change(ahead, behind) + "\n"
        });
        rows.collect()
    };
    let served = changed(&|ahead, behind| {
        let (_, rest) = behind.split_once(' ').expect("a type");
        format!("{ahead} - fuse.made {rest}")
    });
    let mapped = changed(&|ahead, behind| {
        let mut fields: Vec<String> = ahead.split(' ').map(str::to_owned).collect();
        fields[5].push_str(",idmapped");
        format!("{} - {behind}", fields.join(" "))
    });
    let refusal = refused("TOOLS", &file.display().to_string(), ALONE);
    for given in [served.as_str(), &mapped, ""] {
        assert_eq!(held(given), Err(refusal.clone()));
    }
    let unread = held_alone_by(
        "TOOLS",
        &file,
        Err(std::io::ErrorKind::PermissionDenied.into()),
    );
    let rule = "a path whose levels and mounts the command reads: the read gave PermissionDenied";
    let refusal = refused("TOOLS", &file.display().to_string(), rule);
    assert_eq!(unread, Err(refusal));
}

/// A file is read through the pin that its type was read on, so an entry that takes the name behind that read is not the one that is opened.
#[test]
fn a_file_is_opened_through_its_pin_and_not_by_its_name() {
    let dir = Dir::new();
    let (path, other) = (dir.path().join("file"), dir.path().join("other"));
    std::fs::write(&path, "pinned").unwrap();
    std::fs::write(&other, "behind").unwrap();
    let file = regular_opened(&path, 0, |_| std::fs::rename(&other, &path).is_ok());
    let read = std::io::read_to_string(file.expect("the pinned file")).unwrap();
    assert_eq!(read, "pinned");
    let behind = std::fs::read_to_string(&path).unwrap();
    assert_eq!(behind, "behind", "premise: the name leads elsewhere");
}

/// A directory with the sticky bit that others can write keeps an entry of the user's from other accounts only where the entry stands on the directory's own mount: a mount over the name shows its own root in the place of the entry below. A directory that others cannot write takes an entry on any local mount. The levels are the case's own, from the entry up.
#[test]
fn a_sticky_directory_keeps_the_entry_on_its_own_mount_alone() {
    let list = "7 1 8:1 / / rw - ext4 /dev/a rw\n8 7 0:9 / /tmp rw - tmpfs tmpfs rw\n";
    let (caller, other) = (1000, 1001);
    let level = |owner: u32, mode: u32, mount: &str| (owner, mode, mount.to_owned());
    let taken = |entry, above| alone(&[entry, above], caller, list);
    assert!(taken(level(caller, 0o755, "8"), level(0, 0o1777, "8")));
    assert!(!taken(level(caller, 0o755, "7"), level(0, 0o1777, "8")));
    assert!(taken(level(caller, 0o755, "7"), level(0, 0o755, "8")));
    assert!(!taken(level(other, 0o755, "8"), level(0, 0o1777, "8")));
    assert!(!taken(level(caller, 0o755, "8"), level(other, 0o1777, "8")));
    assert!(!taken(level(caller, 0o755, "9"), level(0, 0o1777, "9")));
}

/// The mount rule holds at each level above a path's last entry. With the last entry on a local mount, a path is refused where the directory that holds the entry stands on a served mount, and where the root alone does. With each level on a local mount the same path is taken. Root owns every level and nobody else can write one, so only the mount can refuse. The levels are the case's own, from the entry up.
#[test]
fn a_path_with_a_level_above_its_entry_on_a_served_mount_is_refused() {
    let list = "7 1 8:1 / / rw - ext4 /dev/a rw\n8 7 0:9 / /a rw - tmpfs tmpfs rw\n9 7 0:10 / /b rw - fuse.made made rw\n";
    for (mounts, taken) in [
        (["7", "8", "7"], true),
        (["7", "9", "7"], false),
        (["7", "8", "9"], false),
    ] {
        let levels = mounts.map(|mount| (0, 0o755, mount.to_owned()));
        assert_eq!(alone(&levels, 1000, list), taken, "{mounts:?}");
    }
}

/// A refusal of a path states its variable, the path and the rule it breaks: fio's for a path that `/usr/bin/env` reads as an assignment, and the state's for a state directory that does not resolve, with what the read gave.
#[test]
fn a_refused_path_is_stated_with_its_variable_its_value_and_its_rule() {
    let assigned =
        "KESTRIKE_CELL_FIO: /a=b: a path with no =, which /usr/bin/env reads as an assignment";
    let named = fio_named(&|_| Some("/a=b".into()));
    assert_eq!(named, Err(assigned.to_owned()));
    let unresolved =
        "KESTRIKE_CELL_STATE: /dev/null/state: a path that resolves: the read gave NotADirectory";
    let placed = fio_placed(Path::new("/dev/null/state"), Path::new("/fio"));
    assert_eq!(placed, Err(unresolved.to_owned()));
}

/// A path that the walk for a procfs mount cannot follow to its end is refused by fio's variable: it is not shown to be clear of such a mount. So are a path with a level that does not stand, one that leaves a regular file by `..`, and one that needs a 41st link. A path of 40 links is followed and taken, as the kernel follows one.
#[test]
fn a_path_that_the_walk_cannot_follow_is_refused_as_fio_s() {
    let dir = Dir::new();
    // The links of the case are the only ones on its paths.
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let at = |name: &str| root.join(name);
    std::fs::write(at("link0"), "").unwrap();
    for link in 1..=41 {
        let to = format!("link{}", link - 1);
        std::os::unix::fs::symlink(to, at(&format!("link{link}"))).unwrap();
    }
    let named = |path: &Path| fio_named(&|_| Some(path.as_os_str().to_owned()));
    for taken in ["link0", "link40"] {
        assert_eq!(named(&at(taken)), Ok(at(taken)));
    }
    let rule = "a path that leads through no procfs mount and that the walk for one follows to its end, with every level read and at most 40 links";
    for lost in ["absent", "absent/fio", "link0/../link0", "link41"] {
        let refusal = refused("FIO", &at(lost).display().to_string(), rule);
        assert_eq!(named(&at(lost)), Err(refusal), "{lost}");
    }
}

/// An input, or fio's program, at a name whose entry the owner lock's acquisition can act on is refused by its variable ahead of that acquisition, and the entry stands as it was: the lock's own file, whose mode the acquisition sets, each staged record, which it removes, and the discarded record, which it moves. An input at a name beside those is taken with the lock, and stands as well. A staged record that no input names refuses nothing.
#[test]
fn an_input_that_the_lock_s_acquisition_can_remove_is_refused_ahead_of_it() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // A child started through the spawn guard waits for this membership, so none keeps a lock's descriptor past its drop.
    let _live = crate::bind::fixture::Live::enter();
    // The entry `name` of a fresh state directory as the manifest, as fio's program or as neither, handed to the guard and the lock: what they gave, whether the same entry stands behind them, and its path.
    let entered = |name: &str, given: &str| {
        let (state, beside) = (Dir::new(), Dir::new());
        let (entry, apart) = (state.path().join(name), beside.path().join("apart"));
        if name == "cell-discard" {
            // The acquisition moves this entry only where it reads as a mappings record.
            let record = state.path().join("mappings");
            let sample = crate::bind::mappings_tests::sample(None);
            sample.write(&record).unwrap();
            std::fs::rename(&record, &entry).unwrap();
        } else {
            std::fs::write(&entry, "").unwrap();
            std::fs::set_permissions(&entry, PermissionsExt::from_mode(0o644)).unwrap();
        }
        // The open file keeps its inode's number from another.
        let made = std::fs::File::open(&entry).unwrap();
        let numbers = |found: std::fs::Metadata| (found.dev(), found.ino(), found.mode());
        let stood = numbers(made.metadata().unwrap());
        let at = |named: &str| if given == named { &entry } else { &apart };
        let mut variables = variables(beside.path(), "characterization");
        variables.insert(
            "KESTRIKE_CELL_WC_MANIFEST".to_owned(),
            at("manifest").into(),
        );
        let var = |name: &str| variables.get(name).cloned();
        let inputs = Inputs::read(&var).unwrap();
        let owner = std::fs::metadata(state.path()).unwrap().uid();
        let unlocked = |held: &Path| unlocked(&var, &inputs, held, at("fio"));
        let device = beside.path().join("device");
        let taken = guarded_lock_beside(state.path(), owner, &device, unlocked, OwnerLock::acquire);
        let found = std::fs::symlink_metadata(&entry).ok().map(numbers);
        drop(made);
        (taken.map(drop), found == Some(stood), entry)
    };
    let digest = "0123456789abcdef".repeat(4);
    for name in [
        "bind.lock",
        "mappings.tmp",
        "authority.tmp",
        &format!("authority-refused-{digest}.tmp"),
        &format!("authority-unconfirmed-{digest}.tmp"),
        "cell-discard",
    ] {
        let (taken, stands, _) = entered(name, "manifest");
        assert_eq!(taken, Err("KESTRIKE_CELL_WC_MANIFEST".to_owned()), "{name}");
        assert!(stands, "{name} is another entry or none");
    }
    let (taken, stands, entry) = entered("authority.tmp", "fio");
    let rule = "a path that the check reads to an entry apart from the owner lock's file and from each entry of the state directory that the lock's acquisition can remove or move";
    let refusal = refused("FIO", &entry.display().to_string(), rule);
    assert_eq!((taken, stands), (Err(refusal), true));
    for name in ["authority-refused-0.tmp", "authority.tmp.old"] {
        let (taken, stands, _) = entered(name, "manifest");
        assert_eq!((taken, stands), (Ok(()), true), "{name}");
    }
    assert_eq!(entered("mappings.tmp", "neither").0, Ok(()));
}

/// An entry at the stop mark's name that is no regular file refuses the run with the device unread, and is not opened for data. With no entry there the run reaches the probe.
#[test]
fn a_stop_mark_that_is_no_regular_file_is_refused_unopened() {
    let _live = crate::bind::fixture::Live::enter();
    let (root, state) = (Dir::new(), Dir::new());
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let probe = |_: &OwnerLock| Err("the probe".to_owned());
    let read = || unmarked(&host, probe)(&lock).map(drop);
    assert_eq!(read(), Err("the probe".to_owned()));
    let mark = state.path().join("cell-unstopped");
    std::fs::create_dir(&mark).unwrap();
    let mut refused = Ok(());
    let opened = data_opened(&mark, || refused = read());
    let refusal = "cell-unstopped: an entry that is no regular file";
    assert_eq!(refused, Err(refusal.to_owned()));
    assert!(!opened, "an open for data of the mark");
}

/// An owner lock that another descriptor holds refuses the run by the state's variable, and the same directory gives the guard and the lock once it is free. A refusal of the check made ahead of the acquisition makes no lock file in the empty directory.
#[test]
fn a_held_owner_lock_refuses_the_run_by_the_state_s_variable() {
    use std::os::unix::fs::MetadataExt;
    const LOCKED: &str = "KESTRIKE_CELL_STATE: the owner lock: WouldBlock";
    // A child started through the spawn guard waits for this membership, so none keeps a lock's descriptor past its drop.
    let _live = crate::bind::fixture::Live::enter();
    let (state, beside) = (Dir::new(), Dir::new());
    let owner = std::fs::metadata(state.path()).unwrap().uid();
    let device = beside.path().join("device");
    let entered = |unlocked: Result<(), String>| -> Result<(AdmittedDir, OwnerLock), String> {
        let unlocked = |_: &Path| unlocked;
        guarded_lock_beside(state.path(), owner, &device, unlocked, OwnerLock::acquire)
    };
    let input = "KESTRIKE_CELL_TOP";
    assert_eq!(
        entered(Err(input.to_owned())).map(drop),
        Err(input.to_owned())
    );
    assert_eq!(
        names(state.path()),
        Vec::<String>::new(),
        "no lock is asked for"
    );
    let held = OwnerLock::acquire(state.path()).unwrap();
    assert_eq!(entered(Ok(())).map(drop), Err(LOCKED.to_owned()));
    drop(held);
    assert_eq!(entered(Ok(())).map(drop), Ok(()));
}
