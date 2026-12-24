use std::io;
use std::process::{Child, Command, Stdio};
#[cfg(target_os = "linux")]
use std::{
    ffi::CString,
    fs,
    os::fd::AsRawFd,
    os::unix::ffi::OsStrExt,
    os::unix::fs::{PermissionsExt, symlink},
    os::unix::net::UnixListener,
    path::Path,
};

#[cfg(target_os = "linux")]
use super::in_tree;
use super::{committed, running, standing};
use crate::paths::tests::Scratch;
#[cfg(target_os = "linux")]
use crate::tools::no_python::WHOLE;

#[test]
fn words_stand_on_each_line_that_holds_them_whole() {
    let text = b"first line\nthe words here\nagain the words\nthe\nwords\n";
    assert_eq!(standing(text, "the words"), [2, 3]);
    assert_eq!(standing(text, "first line"), [1]);
    assert_eq!(standing(text, "the\nwords"), []);
    assert_eq!(standing(text, "absent"), []);
    assert_eq!(standing(text, ""), []);
    assert_eq!(standing(b"", "the words"), []);
}

/// Each expected place is counted by hand on the eight lines of `text`. The cases reject a
/// search that joins two lines with nothing between them, one that names the line of the first
/// or of the last word for both ends, one that reads an empty line as a word, one that asks
/// for whole words at a place's ends, one that compares the ends of a place and no word
/// between them, one that takes a line's opening `//` off on the first read, and one that
/// takes `//` off inside a line.
#[test]
fn words_run_across_the_white_space_and_the_line_breaks_between_them() {
    let text = b"one two\n  three four\n\nfive  six\n//! seven eight\n/// nine\n// ten\nelev//en\n";
    assert_eq!(running(text, "two three"), Some((1, 2)));
    assert_eq!(running(text, "wo three fo"), Some((1, 2)));
    assert_eq!(running(text, "four five"), Some((2, 4)));
    assert_eq!(running(text, "five six"), Some((4, 4)));
    assert_eq!(running(text, " three\tfour "), Some((2, 2)));
    assert_eq!(running(text, "one two three four five six"), Some((1, 4)));
    assert_eq!(running(text, "hre"), Some((2, 2)));
    assert_eq!(running(text, "eight nine ten"), Some((5, 7)));
    assert_eq!(running(text, "eight /// nine"), Some((5, 6)));
    assert_eq!(running(text, "ten elev//en"), Some((7, 8)));
    assert_eq!(running(text, "ten eleven"), None);
    assert_eq!(running(text, "twothree"), None);
    assert_eq!(running(text, "two four"), None);
    assert_eq!(running(text, "one four three"), None);
    assert_eq!(running(text, "six seven"), Some((4, 5)));
    assert_eq!(running(text, " \t"), None);
    assert_eq!(running(text, ""), None);
    assert_eq!(running(b"", "one two"), None);
}

#[cfg(target_os = "linux")]
fn bound(directory: &Path) -> UnixListener {
    let held = fs::File::open(directory).expect("the directory opens");
    let name = Path::new("/proc/self/fd")
        .join(held.as_raw_fd().to_string())
        .join("socket");
    let socket = UnixListener::bind(name).expect("the socket is bound");
    drop(held);
    socket
}

#[cfg(target_os = "linux")]
fn read(top: &Path, path: &str) -> Option<Vec<u8>> {
    let read = in_tree(top, path, WHOLE).expect("the read has a result");
    read.map(|body| body.to_vec())
}

#[cfg(target_os = "linux")]
#[test]
fn a_tree_file_is_read_through_directories_alone() {
    let scratch = Scratch::new("record-places");
    let top = &scratch.0;
    fs::create_dir_all(top.join("src/inner")).expect("the directories are made");
    fs::write(top.join("src/inner/a.rs"), "text\n").expect("the file is written");
    fs::write(top.join("src/binary"), b"a\0b").expect("the file is written");
    symlink("inner", top.join("src/linked")).expect("the link is made");
    symlink("a.rs", top.join("src/inner/link.rs")).expect("the link is made");
    assert_eq!(read(top, "src/inner/a.rs"), Some(b"text\n".to_vec()));
    let _socket = bound(&top.join("src"));
    let pipe = top.join("src/pipe");
    let pipe = CString::new(pipe.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `pipe` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    for name in [".git", ".GIT", ".git.", ".git ", ".GIT. ."] {
        fs::create_dir_all(top.join(name)).expect("the directory is made");
        fs::write(top.join(name).join("config"), "text\n").expect("the file is written");
    }
    let long = format!("src/{}", "a".repeat(300));
    for path in [
        "src/linked/a.rs",
        "src/inner/link.rs",
        "src/inner",
        "src/inner/missing.rs",
        "src/inner/a.rs/below",
        "src/binary",
        "src/socket",
        "src/pipe",
        "src/pipe/below",
        long.as_str(),
        ".git/config",
        ".GIT/config",
        ".git./config",
        ".git /config",
        ".GIT. ./config",
        "src/./inner/a.rs",
        "src//inner/a.rs",
    ] {
        assert_eq!(read(top, path), None, "{path}");
    }
    let below = top.join("src");
    assert_eq!(read(&below, "inner/a.rs"), Some(b"text\n".to_vec()));
    assert_eq!(read(&below, "../src/inner/a.rs"), None);
    assert_eq!(read(&below, "inner/../inner/a.rs"), None);
}

#[cfg(target_os = "linux")]
#[test]
fn a_socket_and_a_fifo_that_no_one_may_read_name_no_file() {
    let scratch = Scratch::new("record-places");
    let top = &scratch.0;
    fs::create_dir(top.join("src")).expect("the directory is made");
    let _socket = bound(&top.join("src"));
    let fifo = top.join("src/fifo");
    let name = CString::new(fifo.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o000) }, 0);
    let none = fs::Permissions::from_mode(0o000);
    fs::set_permissions(top.join("src/socket"), none).expect("the mode is set");
    for path in ["src/socket", "src/fifo"] {
        assert_eq!(in_tree(top, path, WHOLE), Ok(None), "{path}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_directory_of_the_walk_needs_search_permission_alone() {
    let scratch = Scratch::new("record-places");
    let top = &scratch.0;
    let sealed = top.join("src/sealed");
    fs::create_dir_all(&sealed).expect("the directories are made");
    fs::write(sealed.join("a.rs"), "text\n").expect("the file is written");
    let mode = |mode: u32| {
        fs::set_permissions(&sealed, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(0o100);
    let listed = fs::read_dir(&sealed).map(drop);
    let read = in_tree(top, "src/sealed/a.rs", WHOLE);
    mode(0o700);
    assert_eq!(
        read.map(|body| body.map(|body| body.to_vec())),
        Ok(Some(b"text\n".to_vec()))
    );
    let file = sealed.join("a.rs");
    let refused = in_tree(&file, "src/a.rs", WHOLE).expect_err("the top is no directory");
    assert_eq!(refused, "src/a.rs: Not a directory (os error 20)");
    match listed {
        Err(error) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
        Ok(()) => {
            eprintln!("this user lists a directory of mode 100, so the case shows no walk");
            return;
        }
    }
    mode(0o000);
    let closed = in_tree(top, "src/sealed/a.rs", WHOLE);
    mode(0o700);
    let denied = "src/sealed/a.rs: Permission denied (os error 13)".to_owned();
    assert_eq!(closed, Err(denied));
}

const ID: &str = "0123456789abcdef0123456789abcdef01234567";

fn stand_in(script: &str) -> impl Fn(&[&str], bool) -> io::Result<Child> + '_ {
    move |args, _| {
        Command::new("sh")
            .args(["-c", script, "git"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    }
}

fn blob(script: &str, most: u64) -> Result<Option<Vec<u8>>, String> {
    let read = committed(&stand_in(script), ID, "src/a.rs", most)?;
    Ok(read.map(|body| body.to_vec()))
}

#[test]
fn the_type_git_states_decides_whether_a_blob_is_read() {
    let stated = |kind: &str| {
        format!("case $2 in -t) printf '{kind}';; -s) printf '5\\n';; blob) printf words;; esac")
    };
    assert_eq!(blob(&stated("blob\\n"), 5), Ok(Some(b"words".to_vec())));
    for kind in ["tag\\n", "tree\\n", "commit\\n"] {
        assert_eq!(blob(&stated(kind), 5), Ok(None), "{kind}");
    }
    let opening = "src/a.rs: git cat-file -t states the type ";
    for kind in [
        "",
        "blob",
        "blobs\\n",
        "BLOB\\n",
        "blob\\n\\n",
        "a pack 12\\nblob\\n",
    ] {
        let refused = blob(&stated(kind), 5).expect_err(kind);
        assert!(refused.starts_with(opening), "{kind}: {refused}");
    }
}

#[test]
fn the_size_git_states_decides_whether_a_blob_is_read() {
    let sized = |size: &str, read: &str| {
        format!("case $2 in -t) printf 'blob\\n';; -s) printf '{size}';; blob) {read};; esac")
    };
    let whole = blob(&sized("5\\n", "printf words"), 5);
    assert_eq!(whole, Ok(Some(b"words".to_vec())));
    let above = "src/a.rs: the file holds more than 5 bytes".to_owned();
    let unread = blob(&sized("6\\n", "exit 7"), 5);
    assert_eq!(unread, Err(above), "the read of the blob's bytes starts");
    let unstated = "src/a.rs: git cat-file -s states no size of the file".to_owned();
    for size in [
        "",
        "5",
        "+5\\n",
        " 5\\n",
        "5 \\n",
        "0x5\\n",
        "5\\n5\\n",
        "99999999999999999999\\n",
    ] {
        let refused = blob(&sized(size, "exit 7"), u64::MAX);
        assert_eq!(refused, Err(unstated.clone()), "{size}");
    }
    let fewer = blob(&sized("6\\n", "printf words"), 9);
    let short = "src/a.rs: git cat-file blob gives 5 bytes of a file of 6".to_owned();
    assert_eq!(fewer, Err(short));
    let more = blob(&sized("4\\n", "printf words"), 9);
    assert_eq!(more, Err(past(4)));
}

fn past(size: u64) -> String {
    format!(
        "git cat-file blob {ID}: Git wrote more than {size} bytes to standard output and is stopped"
    )
}

#[test]
fn a_blob_read_ends_one_byte_past_the_size_git_states() {
    let scratch = Scratch::new("record-places");
    let whole = scratch.0.join("whole");
    let script = format!(
        "case $2 in -t) printf 'blob\\n';; -s) printf '5\\n';; \
         blob) head -c 16777216 /dev/zero && : > '{}';; esac",
        whole.display()
    );
    assert_eq!(blob(&script, 9), Err(past(5)));
    assert!(
        !whole.exists(),
        "the stand-in wrote its 16,777,216 bytes to their end"
    );
}
