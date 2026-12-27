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
        let plain = host.instance_and_boot();
        assert!(plain.is_some(), "premise: the plain read gives the pair");
        assert_eq!(host.shown_instance_and_boot(), plain);
    } else {
        super::fixture::not_run("a mount covers an ID file of this host, or the file is absent");
    }
}

#[test]
fn the_soak_s_line_for_an_id_file_whose_reopen_cannot_be_compared_names_its_path_once() {
    use super::held_directory::UNCOMPARED;
    let fixture = Fixture::new(512);
    let entry = fixture.root.join(IDS[0]);
    UNCOMPARED.set(Some(libc::EIO));
    let line = fixture.host.read_instance_and_boot();
    assert_eq!(
        UNCOMPARED.take(),
        None,
        "premise: the read reached the comparison of the reopened file with its pin"
    );
    assert_eq!(
        line,
        Err(format!(
            "{}: the mount of the file board_asset_tag or of its directory could not be read: \
             Input/output error (os error 5)",
            entry.display()
        )),
        "the line's text by hand: the entry's path, which the reader puts first, and the reopen's error, \
         which names the file by its last name"
    );
}
