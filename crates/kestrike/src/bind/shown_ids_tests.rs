//! `Host::shown_instance_and_boot` returns the original IDs when a rename replaces either ID file after its mount
//! check.

use std::fs;
use std::path::Path;

use super::fixture::Fixture;
use super::host::Host;
use super::identity::JUDGED;

const IDS: [&str; 2] = [
    "sys/devices/virtual/dmi/id/board_asset_tag",
    "proc/sys/kernel/random/boot_id",
];

#[test]
fn an_id_file_replaced_behind_the_mount_table_s_judgment_is_not_the_text_read() {
    for file in IDS {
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
        let shown = fixture.host.shown_instance_and_boot();
        JUDGED.set(None);
        let named = fs::read_to_string(&entry).unwrap();
        assert_eq!(named, "another\n", "{file}: the swap ran");
        assert_eq!(shown, recorded, "{file}");
    }
}

#[test]
fn the_running_host_s_ids_read_as_the_plain_read_where_the_mount_table_passes_them() {
    let host = Host::system();
    let passed = IDS.iter().all(|file| {
        let entry = Path::new("/").join(file);
        entry.is_file() && host.kernel(&entry).is_ok()
    });
    if passed {
        let plain = host.instance_and_boot();
        assert!(plain.is_some(), "premise: the plain read gives the pair");
        assert_eq!(host.shown_instance_and_boot(), plain);
    } else {
        super::fixture::not_run("a mount covers an ID file of this host, or the file is absent");
    }
}
