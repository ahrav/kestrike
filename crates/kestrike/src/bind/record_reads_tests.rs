use std::cell::RefCell;
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use super::fixture::{BDF, BOOT, ENI, ENI_BDF, Fixture, INSTANCE, VOLUME};
use super::mappings::Mappings;
use super::mappings_tests::{eni, sample};
use super::record_reads::{Asked, Sysfs, record_reads};

fn planted(record: &Mappings) -> Fixture {
    let fixture = Fixture::new(512);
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
    Asked::new(fixture.state_dir(), volume, address, eni).expect("the arguments are in form")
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
        ]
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
    ];
    assert_eq!(
        lines(&fixture, &asked(&fixture, VOLUME, BDF, Some(ENI)), tree),
        [
            &head[..],
            &[
                format!("{ENI_BDF} driver: ../../drivers/vfio-pci"),
                format!("{ENI_BDF} override: vfio-pci"),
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
    assert_eq!(widened.len(), 1, "{widened:?}");
    assert!(widened[0].starts_with("record: unread: Io("), "{widened:?}");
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
    fs::set_permissions(&dir, Permissions::from_mode(0o770)).expect("the mode is widened");
    assert_eq!(
        lines(&fixture, &asked(&fixture, VOLUME, BDF, None), unread),
        [format!(
            "record: refused: {dir:?} fails the state directory's check of owner, mode and file system"
        )]
    );
    let relative = Asked::new("run".into(), VOLUME, BDF, None).expect("the arguments are in form");
    assert_eq!(
        lines(&fixture, &relative, unread),
        ["record: refused: \"run\" is no absolute path"]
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
            format!("{ENI_BDF} driver: unread: readlink: no such link"),
            format!("{ENI_BDF} override: vfio-pci"),
        ]
    );
    assert_eq!(
        asked_of.into_inner(),
        ["driver", "driver_override", "driver", "driver_override"]
    );
}

fn name(path: &Path) -> String {
    path.file_name()
        .expect("the path names an entry")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn an_argument_outside_its_form_is_refused_by_its_name() {
    let dir = || "/run/kestrike".into();
    assert_eq!(
        Asked::new(dir(), "vol-", BDF, None),
        Err("--volume is no volume ID, as vol-0123456789abcdef0")
    );
    assert_eq!(
        Asked::new(dir(), VOLUME, "0000:00:1F.0", None),
        Err("--address is no PCI address, as 0000:00:1f.0")
    );
    assert_eq!(
        Asked::new(dir(), VOLUME, BDF, Some("eni")),
        Err("--eni is no ENI ID, as eni-0123456789abcdef0")
    );
    assert!(Asked::new(dir(), "vol0123456789abcdef0", BDF, Some(ENI)).is_ok());
}
