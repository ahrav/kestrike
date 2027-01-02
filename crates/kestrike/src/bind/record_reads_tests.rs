use std::cell::RefCell;
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use super::binder_tests::private_base;
use super::fixture::{BDF, BOOT, ENI, ENI_BDF, Fixture, INSTANCE, VOLUME};
use super::host::{INSTANCE_MARK, InstanceMark};
use super::mappings::{Mappings, Marks};
use super::mappings_tests::{eni, sample};
use super::record_reads::{Asked, Sysfs, record_reads};

fn planted(record: &Mappings) -> Fixture {
    let fixture = Fixture::under(&private_base(), 512);
    fs::set_permissions(fixture.state_dir(), Permissions::from_mode(0o700))
        .expect("the state directory is the owner's alone");
    record
        .write(&fixture.state_dir().join("mappings"))
        .expect("the record is written");
    for (bdf, driver, held) in [
        (BDF, "nvme", "(null)\n"),
        (ENI_BDF, "vfio-pci", "vfio-pci\n"),
    ] {
        let pci = fixture.host.pci(bdf);
        fs::create_dir_all(&pci).expect("the device's directory is made");
        let _ = fs::remove_file(pci.join("driver"));
        symlink(format!("../../drivers/{driver}"), pci.join("driver"))
            .expect("the driver link is made");
        fs::write(pci.join("driver_override"), held).expect("the override is written");
    }
    fixture
}

fn tree(read: Sysfs<'_>) -> io::Result<String> {
    match read {
        Sysfs::Link(path) => fs::read_link(path).map(|target| target.display().to_string()),
        Sysfs::Text(path) => fs::read_to_string(path),
    }
}

fn asked(fixture: &Fixture, volume: &str, address: &str, eni: Option<&str>) -> Asked {
    Asked::new(fixture.state_dir(), Some(volume), address, eni).expect("the arguments are in form")
}

fn lines(
    fixture: &Fixture,
    asked: &Asked,
    sysfs: impl Fn(Sysfs<'_>) -> io::Result<String>,
) -> Vec<String> {
    let mut out = Vec::new();
    record_reads(&fixture.host, asked, sysfs, &mut out).expect("the report is written");
    String::from_utf8(out)
        .expect("the report is UTF-8")
        .lines()
        .map(str::to_owned)
        .collect()
}

fn unread(_: Sysfs<'_>) -> io::Result<String> {
    panic!("the word read a device");
}

fn unstated(bdf: &str) -> String {
    format!("{bdf} function: unstated: the record states no mark")
}

fn recorded(eni: Option<(&str, &str)>) -> String {
    let (id, bdf) = eni.unwrap_or(("none", "none"));
    format!(
        "record: instance={INSTANCE} boot={BOOT} nvme.volume={VOLUME} nvme.bdf={BDF} eni.id={id} eni.bdf={bdf}"
    )
}

#[test]
fn a_record_of_this_boot_volume_and_address_gets_its_controller_read() {
    let fixture = planted(&sample(None));
    assert_eq!(
        lines(
            &fixture,
            &asked(&fixture, "vol0123456789abcdef0", BDF, None),
            tree
        ),
        [
            recorded(None),
            format!("boot now: {BOOT}"),
            format!("{BDF} driver: ../../drivers/nvme"),
            format!("{BDF} override: (null)"),
            unstated(BDF),
        ]
    );
}

#[test]
fn a_device_s_function_line_states_what_the_record_s_mark_and_the_host_s_show() {
    let mut record = sample(None);
    record.eni = Some(eni(0));
    record.marks = Marks {
        nvme: Some(InstanceMark::of(41)),
        eni: Some(InstanceMark::of(42)),
    };
    let fixture = planted(&record);
    let whole = asked(&fixture, VOLUME, BDF, Some(ENI));
    let shows = |bdf: &str, mark: &str| {
        fs::write(fixture.host.pci(bdf).join(INSTANCE_MARK), mark).expect("the mark is written");
    };
    shows(BDF, "41\n");
    shows(ENI_BDF, "7\n");
    let read = lines(&fixture, &whole, tree);
    assert_eq!(read.len(), 8, "{read:?}");
    assert_eq!(
        [&read[4], &read[7]],
        [
            &format!("{BDF} function: the one that the bind moved"),
            &format!("{ENI_BDF} function: another one than the bind moved"),
        ]
    );
    shows(BDF, "none\n");
    assert_eq!(
        lines(&fixture, &whole, tree)[4],
        format!("{BDF} function: unread: the host shows no mark")
    );
    let record = fixture.state_dir().join("mappings");
    let later = fs::read_to_string(&record).expect("the record is read");
    let later = later.replace(BOOT, "6f2a9a1c-0000-4000-8000-000000000009");
    fs::write(&record, later).expect("the record is written");
    shows(BDF, "41\n");
    let other_boot = lines(&fixture, &whole, unread);
    assert_eq!(
        other_boot[2..],
        ["record: of another boot: no read of a device"]
    );
}

#[test]
fn a_recorded_eni_is_read_only_for_the_eni_given() {
    let mut record = sample(None);
    record.eni = Some(eni(0));
    let fixture = planted(&record);
    let head = [
        recorded(Some((ENI, ENI_BDF))),
        format!("boot now: {BOOT}"),
        format!("{BDF} driver: ../../drivers/nvme"),
        format!("{BDF} override: (null)"),
        unstated(BDF),
    ];
    assert_eq!(
        lines(&fixture, &asked(&fixture, VOLUME, BDF, Some(ENI)), tree),
        [
            &head[..],
            &[
                format!("{ENI_BDF} driver: ../../drivers/vfio-pci"),
                format!("{ENI_BDF} override: vfio-pci"),
                unstated(ENI_BDF),
            ]
        ]
        .concat()
    );
    let other = format!("record: names ENI {ENI}, not the ENI given: no read of its device");
    for given in [None, Some("eni-0123456789abcdef1")] {
        let read = |read: Sysfs<'_>| match read {
            Sysfs::Link(path) | Sysfs::Text(path)
                if path.starts_with(fixture.host.pci(ENI_BDF)) =>
            {
                panic!("the word read the ENI's device")
            }
            read => tree(read),
        };
        assert_eq!(
            lines(&fixture, &asked(&fixture, VOLUME, BDF, given), read),
            [&head[..], std::slice::from_ref(&other)].concat()
        );
    }
}

#[test]
fn a_record_of_another_volume_address_boot_or_instance_gets_no_device_read() {
    let fixture = planted(&sample(None));
    let behind = |line: &str| vec![recorded(None), format!("boot now: {BOOT}"), line.to_owned()];
    assert_eq!(
        lines(
            &fixture,
            &asked(&fixture, "vol-0123456789abcdef1", BDF, None),
            unread
        ),
        behind(&format!(
            "record: names volume {VOLUME}, not vol-0123456789abcdef1: no read of a device"
        ))
    );
    assert_eq!(
        lines(
            &fixture,
            &asked(&fixture, VOLUME, "0000:00:1e.0", None),
            unread
        ),
        behind(&format!(
            "record: names address {BDF}, not 0000:00:1e.0: no read of a device"
        ))
    );
    let whole = asked(&fixture, VOLUME, BDF, None);
    fixture.file(
        "proc/sys/kernel/random/boot_id",
        "6f2a9a1c-0000-4000-8000-000000000002\n",
    );
    assert_eq!(
        lines(&fixture, &whole, unread),
        [
            recorded(None),
            "boot now: 6f2a9a1c-0000-4000-8000-000000000002".to_owned(),
            "record: of another boot: no read of a device".to_owned(),
        ]
    );
    fixture.file(
        "sys/devices/virtual/dmi/id/board_asset_tag",
        "i-0123456789abcdef1\n",
    );
    assert_eq!(
        lines(&fixture, &whole, unread)[2],
        "record: of another instance: no read of a device"
    );
    fixture.file("proc/sys/kernel/random/boot_id", &format!("{BOOT}\n"));
    assert_eq!(
        lines(&fixture, &whole, unread),
        behind("record: of another instance: no read of a device")
    );
    let mut client = sample(None);
    client.nvme = None;
    client.eni = Some(eni(0));
    let fixture = planted(&client);
    assert_eq!(
        lines(&fixture, &asked(&fixture, VOLUME, BDF, Some(ENI)), unread)[2],
        "record: names no volume: no read of a device"
    );
}

#[test]
fn a_record_the_reader_refuses_is_one_line_and_no_further_read() {
    let fixture = planted(&sample(None));
    let whole = asked(&fixture, VOLUME, BDF, None);
    let record = fixture.state_dir().join("mappings");
    let text = fs::read_to_string(&record).expect("the record is read");
    fs::write(&record, text.replace("nvme.bdf=0000:00:1f.0\n", "")).expect("the record is cut");
    assert_eq!(
        lines(&fixture, &whole, unread),
        ["record: unread: Format(\"nvme.bdf\")"]
    );
    fs::write(&record, &text).expect("the record is restored");
    fs::set_permissions(&record, Permissions::from_mode(0o664)).expect("the mode is widened");
    let widened = lines(&fixture, &whole, unread);
    let refused = format!(
        "record: unread: Io(Custom {{ kind: InvalidData, error: Unruled {{ path: \"{}\", owner: {}, mode: 0664 }} }})",
        record.display(),
        super::fixture::euid()
    );
    assert_eq!(widened, [refused]);
    fs::remove_file(&record).expect("the record is removed");
    assert_eq!(
        lines(&fixture, &whole, unread),
        [format!(
            "record: none: {:?} holds no mappings record",
            fixture.state_dir()
        )]
    );
}

#[test]
fn a_state_directory_outside_the_owner_s_alone_is_refused_ahead_of_the_record() {
    let fixture = planted(&sample(None));
    let dir = fixture.state_dir();
    fs::remove_file(dir.join("mappings")).expect("the record is removed");
    fs::set_permissions(&dir, Permissions::from_mode(0o770)).expect("the mode is widened");
    assert_eq!(
        lines(&fixture, &asked(&fixture, VOLUME, BDF, None), unread),
        [format!(
            "record: refused: {dir:?} fails the state directory's check of owner, mode and file system"
        )]
    );
    let relative =
        Asked::new("run".into(), Some(VOLUME), BDF, None).expect("the arguments are in form");
    assert_eq!(
        lines(&fixture, &relative, unread),
        ["record: refused: \"run\" is no absolute path"]
    );
}

#[test]
fn a_state_directory_with_no_entry_is_refused_with_the_error_of_the_call_that_failed() {
    let fixture = planted(&sample(None));
    let dir = fixture.state_dir();
    fs::remove_dir_all(&dir).expect("the directory is removed");
    assert_eq!(
        lines(&fixture, &asked(&fixture, VOLUME, BDF, None), unread),
        [format!(
            "record: refused: {dir:?} could not be examined: No such file or directory (os error 2)"
        )]
    );
}

#[test]
fn a_device_read_past_its_bound_is_a_line_and_the_word_goes_on() {
    let mut record = sample(None);
    record.eni = Some(eni(0));
    let fixture = planted(&record);
    let asked_of: RefCell<Vec<String>> = RefCell::default();
    let stuck = |read: Sysfs<'_>| {
        let (Sysfs::Link(path) | Sysfs::Text(path)) = read;
        asked_of.borrow_mut().push(name(path));
        match read {
            Sysfs::Text(path) if path.starts_with(fixture.host.pci(BDF)) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "tool 7 passed its deadline",
            )),
            Sysfs::Link(path) if path.starts_with(fixture.host.pci(ENI_BDF)) => {
                Err(io::Error::other("readlink: no such link\n"))
            }
            read => tree(read),
        }
    };
    let read = lines(&fixture, &asked(&fixture, VOLUME, BDF, Some(ENI)), stuck);
    assert_eq!(
        read[2..],
        [
            format!("{BDF} driver: ../../drivers/nvme"),
            format!(
                "{BDF} override: no answer inside the read's bound: tool 7 passed its deadline"
            ),
            unstated(BDF),
            format!("{ENI_BDF} driver: unread: readlink: no such link"),
            format!("{ENI_BDF} override: vfio-pci"),
            unstated(ENI_BDF),
        ]
    );
    assert_eq!(
        asked_of.into_inner(),
        ["driver", "driver_override", "driver", "driver_override"]
    );
}

const STOCK: &str =
    "/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n";

#[test]
fn a_device_entry_that_a_mount_covers_is_unread_and_its_reader_is_not_asked() {
    let mut record = sample(None);
    record.eni = Some(eni(0));
    let fixture = planted(&record);
    let whole = asked(&fixture, VOLUME, BDF, Some(ENI));
    let asked_of: RefCell<Vec<String>> = RefCell::default();
    let noted = |read: Sysfs<'_>| {
        let (Sysfs::Link(path) | Sysfs::Text(path)) = read;
        let device = path.parent().expect("the entry stands in a device");
        asked_of
            .borrow_mut()
            .push(format!("{}/{}", name(device), name(path)));
        tree(read)
    };
    fixture.mounts(STOCK);
    assert_eq!(
        lines(&fixture, &whole, noted)[2..],
        [
            format!("{BDF} driver: ../../drivers/nvme"),
            format!("{BDF} override: (null)"),
            unstated(BDF),
            format!("{ENI_BDF} driver: ../../drivers/vfio-pci"),
            format!("{ENI_BDF} override: vfio-pci"),
            unstated(ENI_BDF),
        ]
    );
    for (covered, at, reads) in [
        (format!("{BDF}/driver"), 2, 3),
        (format!("{BDF}/driver_override"), 3, 3),
        (format!("{ENI_BDF}/driver"), 5, 3),
        (format!("{ENI_BDF}/driver_override"), 6, 3),
        (ENI_BDF.to_owned(), 5, 2),
    ] {
        fixture.mounts(&format!(
            "{STOCK}tmpfs /sys/bus/pci/devices/{covered} tmpfs rw 0 0\n"
        ));
        asked_of.borrow_mut().clear();
        let read = lines(&fixture, &whole, noted);
        assert_eq!(read.len(), 8, "{read:?}");
        assert!(
            read[at].ends_with(": unread: a mount covers the entry"),
            "{covered}: {read:?}"
        );
        let asked_of = asked_of.borrow();
        assert_eq!(asked_of.len(), reads, "{covered}: {asked_of:?}");
        assert!(
            asked_of
                .iter()
                .all(|entry| *entry != covered && !entry.starts_with(&format!("{covered}/"))),
            "{covered}: {asked_of:?}"
        );
    }
}

#[test]
fn a_record_with_a_second_line_of_a_key_is_unread_and_gets_no_device_read() {
    let fixture = planted(&sample(None));
    let record = fixture.state_dir().join("mappings");
    let text = fs::read_to_string(&record).expect("the record is read");
    let twice = text.replace(
        "nvme.bdf=0000:00:1f.0\n",
        "nvme.bdf=0000:00:1f.0\nnvme.bdf=0000:00:1e.0\n",
    );
    assert_ne!(twice, text, "premise: the record holds the address line");
    fs::write(&record, twice).expect("the record is written");
    let read = lines(&fixture, &asked(&fixture, VOLUME, BDF, None), unread);
    assert_eq!(read.len(), 1, "{read:?}");
    assert!(read[0].starts_with("record: unread: "), "{read:?}");
}

#[test]
fn a_record_of_another_format_prints_its_format_and_this_build_s_behind_the_refusal() {
    let fixture = planted(&sample(None));
    let whole = asked(&fixture, VOLUME, BDF, None);
    let record = fixture.state_dir().join("mappings");
    let text = fs::read_to_string(&record).expect("the record is read");
    let rest = text
        .strip_prefix("format=4\n")
        .expect("premise: the writer's first line states format 4");
    let mut seen = Vec::new();
    for first in [
        "format=3\n",
        "format=6\n",
        "",
        "format=0\n",
        "format=03\n",
        "format=4294967296\n",
    ] {
        fs::write(&record, format!("{first}{rest}")).expect("the record is written");
        seen.push(lines(&fixture, &whole, unread));
    }
    let plain = ["record: unread: Version".to_owned()];
    assert_eq!(
        seen,
        [
            vec!["record: unread: OtherVersion { record: 3, build: 5 }".to_owned()],
            vec!["record: unread: OtherVersion { record: 6, build: 5 }".to_owned()],
            plain.to_vec(),
            plain.to_vec(),
            plain.to_vec(),
            plain.to_vec(),
        ]
    );
}

#[test]
fn an_eni_given_for_a_record_that_names_none_is_a_line_of_its_own() {
    let fixture = planted(&sample(None));
    let read = lines(&fixture, &asked(&fixture, VOLUME, BDF, Some(ENI)), tree);
    assert_eq!(
        read[2..],
        [
            format!("{BDF} driver: ../../drivers/nvme"),
            format!("{BDF} override: (null)"),
            unstated(BDF),
            "record: names no ENI: no read of its device".to_owned(),
        ]
    );
}

#[test]
fn a_value_with_a_blank_or_a_control_character_prints_quoted() {
    let fixture = planted(&sample(None));
    let whole = asked(&fixture, VOLUME, BDF, None);
    let pci = fixture.host.pci(BDF);
    fs::write(pci.join("driver_override"), "(null) \n").expect("the override is written");
    assert_eq!(
        lines(&fixture, &whole, tree)[3],
        format!("{BDF} override: \"(null) \"")
    );
    fs::write(pci.join("driver_override"), "vfio-pci\n\n").expect("the override is written");
    assert_eq!(
        lines(&fixture, &whole, tree)[3],
        format!("{BDF} override: \"vfio-pci\\n\"")
    );
    let record = fixture.state_dir().join("mappings");
    let text = fs::read_to_string(&record).expect("the record is read");
    let odd = text.replace(
        &format!("instance={INSTANCE}\n"),
        "instance=i-01 boot x\r\u{1b}[2K\n",
    );
    assert_ne!(odd, text, "premise: the record holds the instance line");
    fs::write(&record, odd).expect("the record is written");
    let read = lines(&fixture, &whole, unread);
    assert!(
        read[0].starts_with("record: instance=\"i-01 boot x\\r\\u{1b}[2K\" boot="),
        "{read:?}"
    );
    assert_eq!(
        read[2..],
        ["record: of another instance: no read of a device"]
    );
}

fn name(path: &Path) -> String {
    path.file_name()
        .expect("the path names an entry")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn a_function_s_inode_is_its_own_directory_s_behind_the_link_and_none_where_covered_or_no_directory()
 {
    use std::os::unix::fs::MetadataExt;
    let fixture = planted(&sample(None));
    fixture.mounts(STOCK);
    let host = &fixture.host;
    let own = fs::symlink_metadata(host.pci(BDF)).expect("the function's directory");
    assert!(
        own.is_dir(),
        "premise: the fixture's entry is the directory"
    );
    assert_eq!(host.function_inode(BDF), Some(own.ino()));
    let linked = "0000:00:1d.0";
    symlink(BDF, host.pci(linked)).expect("an entry that links the function's directory");
    let link = fs::symlink_metadata(host.pci(linked)).expect("the link");
    assert_ne!(
        link.ino(),
        own.ino(),
        "premise: the link has an inode of its own"
    );
    assert_eq!(host.function_inode(linked), Some(own.ino()));
    assert_ne!(
        host.function_inode(ENI_BDF),
        Some(own.ino()),
        "two functions"
    );
    assert_eq!(host.function_inode("0000:00:1c.0"), None, "no entry");
    fs::write(host.pci("0000:00:1b.0"), "").expect("a file at an address");
    assert_eq!(host.function_inode("0000:00:1b.0"), None, "no directory");
    fixture.mounts(&format!(
        "{STOCK}tmpfs /sys/bus/pci/devices/{BDF} tmpfs rw 0 0\n"
    ));
    assert_eq!(host.function_inode(BDF), None, "a covered entry");
}

#[test]
fn an_argument_outside_its_form_is_refused_by_its_name() {
    let dir = || "/run/kestrike".into();
    assert_eq!(
        Asked::new(dir(), Some("vol-"), BDF, None),
        Err("--volume is no volume ID, as vol-0123456789abcdef0")
    );
    assert_eq!(
        Asked::new(dir(), Some(VOLUME), "0000:00:1F.0", None),
        Err("--address is no PCI address, as 0000:00:1f.0")
    );
    assert_eq!(
        Asked::new(dir(), Some(VOLUME), BDF, Some("eni")),
        Err("--eni is no ENI ID, as eni-0123456789abcdef0")
    );
    assert_eq!(
        Asked::new(dir(), None, BDF, None),
        Err("--volume or --eni is required")
    );
    assert!(Asked::new(dir(), Some("vol0123456789abcdef0"), BDF, Some(ENI)).is_ok());
    assert!(Asked::new(dir(), None, ENI_BDF, Some(ENI)).is_ok());
}

#[test]
fn a_function_s_record_is_read_by_its_eni_with_no_volume_given() {
    let mut record = sample(None);
    record.nvme = None;
    record.eni = Some(eni(0));
    let fixture = planted(&record);
    let function = |address: &str, id: &str| {
        Asked::new(fixture.state_dir(), None, address, Some(id)).expect("the arguments are in form")
    };
    let head = [
        format!(
            "record: instance={INSTANCE} boot={BOOT} nvme.volume=none nvme.bdf=none eni.id={ENI} eni.bdf={ENI_BDF}"
        ),
        format!("boot now: {BOOT}"),
    ];
    let behind = |lines: &[String]| [&head[..], lines].concat();
    let read = [
        format!("{ENI_BDF} driver: ../../drivers/vfio-pci"),
        format!("{ENI_BDF} override: vfio-pci"),
        unstated(ENI_BDF),
    ];
    assert_eq!(
        lines(&fixture, &function(ENI_BDF, ENI), tree),
        behind(&read)
    );
    let other = "eni-0123456789abcdef1";
    assert_eq!(
        lines(&fixture, &function(ENI_BDF, other), unread),
        behind(&[format!(
            "record: names ENI {ENI}, not {other}: no read of a device"
        )])
    );
    assert_eq!(
        lines(&fixture, &function(BDF, ENI), unread),
        behind(&[format!(
            "record: names address {ENI_BDF}, not {BDF}: no read of a device"
        )])
    );
}

#[test]
fn a_function_read_names_a_volume_the_record_holds_and_leaves_its_controller_unread() {
    let mut record = sample(None);
    record.eni = Some(eni(0));
    let fixture = planted(&record);
    let asked = Asked::new(fixture.state_dir(), None, ENI_BDF, Some(ENI)).unwrap();
    let read = |read: Sysfs<'_>| match read {
        Sysfs::Link(path) | Sysfs::Text(path) if path.starts_with(fixture.host.pci(BDF)) => {
            panic!("the word read the controller")
        }
        read => tree(read),
    };
    assert_eq!(
        lines(&fixture, &asked, read).last().unwrap(),
        &format!("record: names volume {VOLUME}, and no volume was given: no read of its device")
    );
    let alone = planted(&sample(None));
    let asked = Asked::new(alone.state_dir(), None, ENI_BDF, Some(ENI)).unwrap();
    assert_eq!(
        lines(&alone, &asked, unread).last().unwrap(),
        "record: names no ENI: no read of a device"
    );
}

/// A refusal of trust names the entry whose bytes were judged. A record that its group can write stands at the
/// record's name in the first read, and at the removal's own name alone in the second, where a removal that
/// ended between its move and its unlink leaves a record. Each read is one line that names the entry that held
/// the record.
///
/// A word that names `mappings` whatever was pinned sends its reader to a name that links nothing.
#[test]
fn a_record_refused_at_the_removal_s_name_is_named_by_that_name() {
    let fixture = planted(&sample(None));
    let whole = asked(&fixture, VOLUME, BDF, None);
    let record = fixture.state_dir().join("mappings");
    let aside = fixture.state_dir().join("mappings.removing");
    fs::set_permissions(&record, Permissions::from_mode(0o664)).expect("the mode is widened");
    let refused = |entry: &Path| {
        format!(
            "record: unread: Io(Custom {{ kind: InvalidData, error: Unruled {{ path: \"{}\", owner: {}, mode: 0664 }} }})",
            entry.display(),
            super::fixture::euid()
        )
    };
    let at_name = lines(&fixture, &whole, unread);
    fs::rename(&record, &aside).expect("the record is set aside");
    let set_aside = lines(&fixture, &whole, unread);
    assert_eq!(
        [at_name, set_aside],
        [vec![refused(&record)], vec![refused(&aside)]],
        "the read of a record at its name, and of one at the removal's name"
    );
}
