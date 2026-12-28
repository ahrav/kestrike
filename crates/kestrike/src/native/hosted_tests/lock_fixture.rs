//! A lock case's [`Client`] holds a `Live` membership from its making to its drop, and its drop removes its scratch root. [`files`] lists each entry of a directory by its kind.

use std::cell::RefCell;
use std::os::unix::fs::symlink;

use super::*;
use crate::bind::fixture::{EDGES, Edge};

/// `Client::new` reports `Edge::Start` when the client joins `Live`; dropping the client reports `Edge::End`.
#[test]
fn a_lock_case_s_client_is_a_live_member_from_its_making_to_its_drop() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let noted = Rc::clone(&seen);
    EDGES.set(Some(Box::new(move |edge| noted.borrow_mut().push(edge))));
    let client = Client::new("serve", false);
    let made = seen.borrow().clone();
    drop(client);
    EDGES.set(None);
    assert_eq!(made, [Edge::Start], "the client as made");
    assert_eq!(*seen.borrow(), [Edge::Start, Edge::End], "and as dropped");
}

/// Dropping a client after its scratch root has been renamed panics with a message beginning `remove <root>: `.
#[test]
fn a_lock_case_s_client_fails_its_case_where_it_cannot_remove_its_scratch_root() {
    let client = Client::new("serve", false);
    let aside = client.root.with_extension("aside");
    std::fs::rename(&client.root, &aside).unwrap();
    let named = format!("remove {}: ", client.root.display());
    let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(client)));
    std::fs::remove_dir_all(&aside).unwrap();
    let said = dropped.err().map(|panic| {
        let said = panic.downcast_ref::<String>();
        said.expect("a panic with a formatted message").clone()
    });
    let reported = said.as_ref().is_some_and(|said| said.starts_with(&named));
    assert!(reported, "{said:?}");
}

/// [`files`] uses the entry name as the key for a regular file and appends `/directory`, `/link`, or `/socket` for a directory, symlink, or socket, respectively.
#[test]
fn the_snapshot_of_a_directory_lists_each_entry_by_its_kind() {
    let root = private_scratch("snapshot");
    std::fs::write(root.join("file"), b"bytes").unwrap();
    std::fs::create_dir(root.join("directory")).unwrap();
    symlink("file", root.join("link")).unwrap();
    // The `/proc/self/fd` path fits the Unix socket address regardless of the scratch root's length.
    let held = std::fs::File::open(&root).unwrap();
    let through = format!("/proc/self/fd/{}/socket", held.as_raw_fd());
    drop(std::os::unix::net::UnixListener::bind(through).unwrap());
    let listed = files(&root);
    std::fs::remove_dir_all(&root).unwrap();
    let expected = [
        ("directory/directory", &b""[..]),
        ("file", b"bytes"),
        ("link/link", b"file"),
        ("socket/socket", b""),
    ];
    let expected = expected.map(|(name, bytes)| (name.to_owned(), bytes.to_vec()));
    assert_eq!(listed, expected);
}
