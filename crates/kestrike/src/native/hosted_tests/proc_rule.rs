//! A hosted start checks each path component for a proc file system by the component's open descriptor, whatever the host's mount table says of the path.

use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;

use super::super::hosted::admitted_on;
use super::*;

type Kind = std::io::Result<crate::bind::local_fs::Magic>;

thread_local! {
    /// The device and inode of the directory that [`proc_at_the_marked_directory`] reports as procfs.
    static MARKED: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
}

fn proc_at_the_marked_directory(held: BorrowedFd<'_>) -> Kind {
    let opened = File::from(held.try_clone_to_owned()?);
    let found = opened.metadata()?;
    match MARKED.get() == Some((found.dev(), found.ino())) {
        true => Ok(libc::PROC_SUPER_MAGIC),
        false => crate::bind::local_fs::type_of(held),
    }
}

/// The kernel's `mountinfo` format encodes each space, tab, newline, or backslash in a mount point as a backslash followed by three octal digits. `root` is the row's root field: `/` for a whole file system and a file's path within its file system for a mount on a file.
fn row(id: u32, above: u32, root: &str, at: &Path, kind: &str) -> Vec<u8> {
    let mut row = format!("{id} {above} 0:{id} {root} ").into_bytes();
    for &byte in at.as_os_str().as_bytes() {
        match byte {
            b' ' | b'\t' | b'\n' | b'\\' => row.extend(format!("\\{byte:03o}").bytes()),
            _ => row.push(byte),
        }
    }
    row.extend(format!(" rw,relatime - {kind} {kind} rw\n").bytes());
    row
}

fn host_under(client: &Client, name: &str, rows: &[Vec<u8>]) -> Host {
    let proc = client.root.join(name);
    std::fs::create_dir_all(proc.join("thread-self")).unwrap();
    let own = "25 1 0:24 / /proc rw,nosuid,nodev,noexec,relatime - proc proc rw\n";
    let table = [own.as_bytes(), &rows.concat()].concat();
    std::fs::write(proc.join("thread-self/mountinfo"), table).unwrap();
    Host {
        proc,
        ..Host::system()
    }
}

/// Both directory names require escaping in `mountinfo` rows.
fn client_under_escaped_names() -> (Client, Mappings) {
    let mut client = Client::new("serve", false);
    let [state, bound] = ["a state\\dir", "a bound\tdir"].map(|name| {
        let directory = client.root.join(name);
        let mut private = std::fs::DirBuilder::new();
        private.mode(0o700).create(&directory).unwrap();
        directory
    });
    let entry = bound.join("mappings");
    client.start = Client::start_in(&client.root, "serve", &state, &entry).1;
    (client.state, client.bound) = (state, bound);
    client.plant();
    let inventory = mappings(false);
    inventory.write(&entry).unwrap();
    (client, inventory)
}

/// An uppercase mount point models a case-folding lookup. With the same table, startup rejects either directory before locking and preserves the records when its descriptor reports `PROC_SUPER_MAGIC`; the directory's real type lets startup reach the mappings check.
#[test]
fn a_start_refuses_a_proc_file_system_that_the_mount_table_spells_in_another_case() {
    let client = Client::new("serve", false);
    let admit =
        |host: &Host| admitted_on(host, &client.start, Duration::ZERO, &mut Vec::new()).map(drop);
    let proc =
        "is an entry of a proc file system, which names another directory to another process";
    let stood = files(&client.state);
    let mut hosts = Vec::new();
    for (directory, said) in [
        (&client.state, "--state"),
        (&client.bound, "the mappings' directory"),
    ] {
        let name = directory.file_name().unwrap().to_str().unwrap();
        let spelled = directory.with_file_name(name.to_uppercase());
        assert_ne!(&spelled, directory, "premise: another spelling");
        let table = format!("table-{name}");
        let host = host_under(&client, &table, &[row(26, 1, "/", &spelled, "proc")]);
        let mounts = host.proc_mounts().unwrap();
        let other = mounts.contains(&spelled) && !mounts.contains(directory);
        assert!(
            other,
            "premise: {said}: the table names its proc mount at {spelled:?} alone: {mounts:?}"
        );
        let found = std::fs::metadata(directory).unwrap();
        MARKED.set(Some((found.dev(), found.ino())));
        crate::bind::STAND_IN_TYPE.set(Some(proc_at_the_marked_directory));
        let refused = admit(&host);
        crate::bind::STAND_IN_TYPE.set(None);
        assert_eq!(refused, Err(format!("{said}: {directory:?} {proc}")));
        assert_eq!(files(&client.state), stood, "{said}: the records stand");
        assert_eq!(names(&client.bound), [""; 0], "{said}: no lock");
        hosts.push(host);
    }
    for host in &hosts {
        client.plant();
        let admitted = admit(host);
        let went_on = admitted
            .as_ref()
            .is_err_and(|said| said.starts_with("the mappings: "));
        assert!(went_on, "the control: {admitted:?}");
        let records = names(&client.state);
        assert_eq!(records, ["bind.lock"], "the control took its locks");
    }
}

/// Path lookup reaches the covering mount, so the descriptor reports the visible filesystem type and startup admits the path.
#[test]
fn a_start_admits_a_path_whose_proc_mount_a_later_mount_covers() {
    for covered in [
        "the state directory",
        "the mappings' directory",
        "the entry",
    ] {
        let (client, inventory) = client_under_escaped_names();
        let entry = client.bound.join("mappings");
        let (at, roots) = match covered {
            "the state directory" => (&client.state, ["/"; 2]),
            "the mappings' directory" => (&client.bound, ["/"; 2]),
            _ => (&entry, ["/version", "/mappings"]),
        };
        let rows = [
            row(26, 1, roots[0], at, "proc"),
            row(27, 26, roots[1], at, "tmpfs"),
        ];
        let host = host_under(&client, "table", &rows);
        let mounts = host.proc_mounts();
        let named = mounts.as_ref().is_ok_and(|mounts| mounts.contains(at));
        assert!(
            named,
            "premise: {covered}: the table names a proc mount at {at:?}: {mounts:?}"
        );
        let started = admitted_on(&host, &client.start, Duration::ZERO, &mut Vec::new());
        let (_locks, given, run) = started.unwrap_or_else(|refused| panic!("{covered}: {refused}"));
        assert_eq!(given, inventory, "{covered}: the inventory");
        let hyphens = [8, 13, 18, 23];
        let spelled =
            run.trim()
                .bytes()
                .enumerate()
                .all(|(at, byte)| match hyphens.contains(&at) {
                    true => byte == b'-',
                    false => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
                });
        let identity = run.trim().len() == 36 && spelled;
        assert!(identity, "{covered}: the kernel's identity: {run:?}");
        assert_eq!(
            names(&client.state),
            ["bind.lock"],
            "{covered}: the records"
        );
        let locked = names(&client.bound);
        assert_eq!(locked, ["bind.lock", "mappings"], "{covered}: the locks");
    }
}

#[test]
fn a_start_admits_its_paths_on_a_host_whose_mount_table_cannot_be_read() {
    let (client, inventory) = client_under_escaped_names();
    let proc = client.root.join("no-table");
    std::fs::create_dir_all(proc.join("thread-self")).unwrap();
    let host = Host {
        proc,
        ..Host::system()
    };
    let unread = host.proc_mounts().is_err();
    assert!(unread, "premise: the host's mount table is unreadable");
    let started = admitted_on(&host, &client.start, Duration::ZERO, &mut Vec::new());
    let (_locks, given, _) = started.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(given, inventory, "the inventory");
    assert_eq!(names(&client.state), ["bind.lock"], "the records");
}
