//! `Host::shown_instance_and_boot` returns the original IDs when a rename replaces either ID file after its mount
//! check.

use std::fs;
use std::path::Path;

use super::fixture::Fixture;
use super::host::Host;
use super::identity::{JUDGED, Mounts};

const IDS: [&str; 2] = [
    "sys/devices/virtual/dmi/id/board_asset_tag",
    "proc/sys/kernel/random/boot_id",
];

#[test]
fn an_id_file_replaced_behind_the_mount_table_s_judgment_is_not_the_text_read() {
    type Reader = fn(&Host) -> Option<(String, String)>;
    let readers: [(&str, Reader); 2] = [
        ("a bind's and a start's read", Host::shown_instance_and_boot),
        ("a soak's read", |host| host.read_instance_and_boot().ok()),
    ];
    for (file, (reader, read)) in IDS.iter().flat_map(|file| readers.map(|read| (file, read))) {
        let fixture = Fixture::new(512);
        let recorded = fixture.host.instance_and_boot();
        assert!(recorded.is_some(), "premise: {file}");
        let entry = fixture.root.join(file);
        let planted = entry.with_extension("planted");
        fs::write(&planted, "another\n").unwrap();
        let swap = {
            let entry = entry.clone();
            move |judged: &Path| {
                if judged == entry && planted.exists() {
                    fs::rename(&planted, &entry).unwrap();
                }
            }
        };
        JUDGED.set(Some(Box::new(swap)));
        let shown = read(&fixture.host);
        JUDGED.set(None);
        let named = fs::read_to_string(&entry).unwrap();
        assert_eq!(named, "another\n", "{file}, {reader}: the swap ran");
        assert_eq!(shown, recorded, "{file}, {reader}");
    }
}

#[test]
fn the_instance_id_alone_is_the_text_its_mount_check_saw() {
    let fixture = Fixture::new(512);
    let recorded = fixture.host.instance_and_boot().map(|(id, _)| id);
    assert!(recorded.is_some(), "premise");
    let entry = fixture.root.join(IDS[0]);
    let planted = entry.with_extension("planted");
    fs::write(&planted, "another\n").unwrap();
    let swap = {
        let entry = entry.clone();
        move |judged: &Path| {
            if judged == entry && planted.exists() {
                fs::rename(&planted, &entry).unwrap();
            }
        }
    };
    JUDGED.set(Some(Box::new(swap)));
    let shown = fixture.host.shown_instance();
    JUDGED.set(None);
    assert_eq!(
        fs::read_to_string(&entry).unwrap(),
        "another\n",
        "the swap ran"
    );
    assert_eq!(shown, recorded);
}

#[test]
fn the_running_host_s_ids_read_as_the_plain_read_where_the_mount_table_passes_them() {
    let host = Host::system();
    let passed = IDS.iter().all(|file| {
        let entry = Path::new("/").join(file);
        entry.is_file() && host.kernel(&entry).is_ok()
    });
    if passed {
        assert_eq!(host.shown_instance_and_boot(), host.instance_and_boot());
    } else {
        eprintln!("not run: a mount covers an ID file of this host, or the file is absent");
    }
}

const BOOT: &str = "proc/sys/kernel/random/boot_id";
const TAG: &str = "sys/devices/virtual/dmi/id/board_asset_tag";

/// Each row expects `true` exactly when `table` shows that looking up `entry` reaches mount `id` of kind `own`.
fn listed(table: &str, rows: &[(u64, &str, &str, bool)]) {
    let fixture = Fixture::new(512);
    let mounts = Mounts::of(table, &fixture.host).unwrap();
    for &(id, own, entry, expected) in rows {
        let found = mounts.lists(id, own, Path::new(entry));
        assert_eq!(found, expected, "mount {id} as {own} for {entry}");
    }
}

#[test]
fn the_table_lists_a_pin_s_mount_only_as_a_reached_mount_of_its_kind_above_the_entry() {
    let plain = "20 20 0:20 / / rw - xfs /dev/root rw\n\
                 21 20 0:21 / /proc rw - proc proc rw\n\
                 22 20 0:22 / /sys rw - sysfs sysfs rw\n\
                 24 20 0:24 / /mnt rw - proc proc rw\n\
                 25 22 0:25 / /sys/devices/virtual rw - tmpfs tmpfs rw\n";
    listed(
        plain,
        &[
            (21, "proc", BOOT, true),
            (22, "sysfs", TAG, true),
            (25, "sysfs", TAG, false),
            (24, "proc", BOOT, false),
            (20, "proc", BOOT, false),
            (99, "proc", BOOT, false),
        ],
    );
    let bound = format!("{plain}23 21 0:21 /sys /proc/sys ro - proc proc ro\n");
    listed(
        &bound,
        &[(23, "proc", BOOT, true), (21, "proc", BOOT, true)],
    );
    let stacked = "20 20 0:20 / / rw - xfs /dev/root rw\n\
                   21 20 0:21 / /proc rw - proc proc rw\n\
                   27 21 0:21 /sys/kernel/random/uuid /proc/sys/kernel/random/boot_id rw - proc proc rw\n\
                   28 21 0:28 / /proc rw - proc proc rw\n";
    listed(
        stacked,
        &[(27, "proc", BOOT, false), (28, "proc", BOOT, true)],
    );
}
