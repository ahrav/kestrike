use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

use kestrike_tools::python::hexdigest;

use super::bind_read::{Ran, Tree, shell};
use super::{joined, read};
use crate::readiness_words::top;

const RUNBOOK: &str = "docs/runbooks/failover/RB-bind-volume.md";
const TIMEOUT_READS: &str = "scripts/bind-timeout-reads.sh";
const BOOT: &str = "11111111-2222-3333-4444-555555555555";
const VOLUME: &str = "vol-0123456789abcdef0";
const CONTROLLER: &str = "0000:00:1f.0";
const INTERFACE: &str = "0000:00:05.0";
const ENI: &str = "eni-0123456789abcdef0";
const RECORD: [&str; 7] = [
    "format=3",
    "instance=i-0123456789abcdef0",
    "boot=11111111-2222-3333-4444-555555555555",
    "nvme.volume=vol-0123456789abcdef0",
    "nvme.bdf=0000:00:1f.0",
    "eni.id=eni-0123456789abcdef0",
    "eni.bdf=0000:00:05.0",
];

fn rewritten(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "the script's text lacks {from:?}");
    text.replace(from, to)
}

fn written(path: &str, text: &str) {
    fs::write(path, text).unwrap_or_else(|error| panic!("{path}: {error}"));
}

fn directory(path: &str, mode: u32) {
    DirBuilder::new()
        .recursive(true)
        .create(path)
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    fs::set_permissions(path, Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("{path}: {error}"));
}

fn timeout_reads(root: &str) -> String {
    let owner = fs::metadata(root)
        .unwrap_or_else(|error| panic!("{root}: {error}"))
        .uid();
    let devices = format!("{root}/sys/bus/pci/devices");
    for (address, driver, state) in [
        (CONTROLLER, "nvme", "(null)"),
        (INTERFACE, "vfio-pci", "vfio-pci"),
    ] {
        directory(&format!("{devices}/{address}"), 0o700);
        symlink(
            format!("../../drivers/{driver}"),
            format!("{devices}/{address}/driver"),
        )
        .expect("the driver link is made");
        written(
            &format!("{devices}/{address}/driver_override"),
            &format!("{state}\n"),
        );
    }
    directory(&format!("{root}/proc"), 0o700);
    written(&format!("{root}/proc/boot_id"), &format!("{BOOT}\n"));
    let text = fs::read_to_string(top().join(TIMEOUT_READS)).expect("the script is read");
    let text = rewritten(&text, "-user 0", &format!("-user {owner}"));
    let text = rewritten(&text, "\"$d\" = /", &format!("\"$d\" = {root}"));
    let text = rewritten(&text, "/sys/bus/pci/devices", &devices);
    rewritten(
        &text,
        "/proc/sys/kernel/random/boot_id",
        &format!("{root}/proc/boot_id"),
    )
}

fn state(root: &str, name: &str, mode: u32, record: &[&str]) -> String {
    let path = format!("{root}/{name}");
    directory(&path, mode);
    written(&format!("{path}/mappings"), &(record.join("\n") + "\n"));
    fs::set_permissions(format!("{path}/mappings"), Permissions::from_mode(0o600))
        .expect("the record's mode is set");
    path
}

fn behind_record(ran: &Ran, record: &[&str]) -> Vec<String> {
    assert_eq!(ran.err, "");
    assert_eq!(ran.code, Some(0));
    let lines = ran.lines();
    assert_eq!(
        lines[..record.len().min(lines.len())],
        *record,
        "{}",
        ran.out
    );
    let mut rest: Vec<String> = lines[record.len()..]
        .iter()
        .map(|line| (*line).to_owned())
        .collect();
    rest.sort();
    rest
}

fn named_by_digest(runbook: &str, script: &str) {
    let bytes = fs::read(top().join(script)).unwrap_or_else(|error| panic!("{script}: {error}"));
    let named = format!(
        "`sha256sum {{bind_checkout}}/{script}` prints `{}`",
        hexdigest(&bytes)
    );
    assert!(runbook.contains(&named), "{RUNBOOK} lacks: {named}");
}

#[test]
fn the_bind_runbook_names_each_script_of_step_3_by_the_sha_256_of_its_bytes() {
    let runbook = joined(&read(RUNBOOK));
    named_by_digest(&runbook, TIMEOUT_READS);
}

#[test]
fn the_timeout_read_reads_a_device_only_for_a_record_of_this_boot_its_volume_and_its_address() {
    let tree = Tree::new();
    let root = tree.path().to_str().expect("the scratch path is UTF-8");
    let text = timeout_reads(root);
    let state = state(root, "state", 0o700, &RECORD);
    let run = |arguments: &[&str]| shell(&text, &[&["sh", &state], arguments].concat(), &[]);
    let boot = format!("boot now: {BOOT}");
    let controller = [
        format!("{CONTROLLER} driver: ../../drivers/nvme"),
        format!("{CONTROLLER} override: (null)"),
    ];
    let interface = [
        format!("{INTERFACE} driver: ../../drivers/vfio-pci"),
        format!("{INTERFACE} override: vfio-pci"),
    ];
    let sorted = |lines: &[&str]| {
        let mut lines: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
        lines.sort();
        lines
    };
    assert_eq!(
        behind_record(&run(&["vol0123456789abcdef0", CONTROLLER, ENI]), &RECORD),
        sorted(&[
            &boot,
            &controller[0],
            &controller[1],
            &interface[0],
            &interface[1],
            "override lines asked: 2",
        ])
    );
    let other = format!("eni.bdf={INTERFACE}: not the ENI of the command as run: no read");
    for eni in [&[][..], &["eni-0123456789abcdef1"][..]] {
        assert_eq!(
            behind_record(&run(&[&[VOLUME, CONTROLLER], eni].concat()), &RECORD),
            sorted(&[
                &boot,
                &controller[0],
                &controller[1],
                &other,
                "override lines asked: 1",
            ])
        );
    }
    let moved = format!("nvme.bdf={CONTROLLER}: not step 1's address 0000:00:1e.0: no read");
    assert_eq!(
        behind_record(&run(&[VOLUME, "0000:00:1e.0", ENI]), &RECORD),
        sorted(&[&boot, &moved, "override lines asked: 0"])
    );
    let volume = "record: names no one nvme.volume=vol-0123456789abcdef1, step 1's volume: no read";
    assert_eq!(
        behind_record(&run(&["vol-0123456789abcdef1", CONTROLLER, ENI]), &RECORD),
        sorted(&[&boot, volume, "override lines asked: 0"])
    );
    written(&format!("{root}/proc/boot_id"), "another\n");
    assert_eq!(
        behind_record(&run(&[VOLUME, CONTROLLER, ENI]), &RECORD),
        sorted(&[
            "boot now: another",
            "record: of no boot or of another",
            "override lines asked: 0",
        ])
    );
}

#[test]
fn the_timeout_read_opens_a_record_only_as_a_regular_file_in_directories_of_its_owner_alone() {
    let tree = Tree::new();
    let root = tree.path().to_str().expect("the scratch path is UTF-8");
    let text = timeout_reads(root);
    let run = |state: &str| shell(&text, &["sh", state, VOLUME, CONTROLLER], &[]);
    let boot = format!("boot now: {BOOT}");
    let shared = state(root, "shared", 0o770, &RECORD);
    let listed = behind_record(&run(&shared), &[]);
    assert_eq!(listed.len(), 4, "{listed:?}");
    assert!(listed[0].starts_with("-rw-------"), "{listed:?}");
    assert_eq!(listed[1], boot);
    assert!(listed[2].starts_with("drwxrwx---"), "{listed:?}");
    assert_eq!(listed[3], "override lines asked: 0");
    let pipe = format!("{root}/pipe");
    directory(&pipe, 0o700);
    let made = shell(
        "mkfifo -m 600 \"$1\"",
        &["sh", &format!("{pipe}/mappings")],
        &[],
    );
    assert_eq!((made.code, made.err.as_str()), (Some(0), ""));
    let listed = behind_record(&run(&pipe), &[]);
    assert_eq!(listed.len(), 4, "{listed:?}");
    assert_eq!(listed[0], boot);
    assert!(listed[1].starts_with("drwx------"), "{listed:?}");
    assert_eq!(listed[2], "override lines asked: 0");
    assert!(listed[3].starts_with("prw-------"), "{listed:?}");
    let relative = shell(&text, &["sh", "state", VOLUME, CONTROLLER], &[]);
    assert_eq!(
        behind_record(&relative, &[]),
        [
            boot.as_str(),
            "override lines asked: 0",
            "record: refused: state is no absolute path",
        ]
    );
}

#[test]
fn the_timeout_read_reads_nothing_for_an_argument_outside_its_form() {
    let tree = Tree::new();
    let root = tree.path().to_str().expect("the scratch path is UTF-8");
    let text = timeout_reads(root);
    let state = state(root, "state", 0o700, &RECORD);
    for (arguments, said) in [
        (
            &[&state[..], VOLUME][..],
            "usage: bind-timeout-reads.sh STATE_DIR VOLUME ADDRESS [ENI]",
        ),
        (
            &[&state, "vol-", CONTROLLER],
            "VOLUME is not vol- or vol and hexadecimal digits",
        ),
        (
            &[&state, "vol-0g", CONTROLLER],
            "VOLUME is not vol- or vol and hexadecimal digits",
        ),
        (
            &[&state, VOLUME, "0000:00:1f"],
            "ADDRESS is no PCI address, as 0000:00:1f.0",
        ),
        (
            &[&state, VOLUME, CONTROLLER, "eni-"],
            "ENI is not eni- and hexadecimal digits",
        ),
        (
            &[&state, VOLUME, CONTROLLER, "eni-0x"],
            "ENI is not eni- and hexadecimal digits",
        ),
    ] {
        let ran = shell(&text, &[&["sh"], arguments].concat(), &[]);
        assert_eq!(ran.code, Some(2), "{arguments:?}");
        assert_eq!(ran.out, "", "{arguments:?}");
        assert_eq!(ran.err, format!("bind-timeout-reads.sh: {said}\n"));
    }
}
