use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;

use super::{in_tree, standing};
use crate::paths::tests::Scratch;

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

#[test]
fn a_tree_file_is_read_through_directories_alone() {
    let scratch = Scratch::new("record-places");
    let top = &scratch.0;
    fs::create_dir_all(top.join("src/inner")).expect("the directories are made");
    fs::write(top.join("src/inner/a.rs"), "text\n").expect("the file is written");
    fs::write(top.join("src/binary"), b"a\0b").expect("the file is written");
    symlink("inner", top.join("src/linked")).expect("the link is made");
    symlink("a.rs", top.join("src/inner/link.rs")).expect("the link is made");
    let read = |path: &str| in_tree(top, path).expect("the read has a result");
    assert_eq!(read("src/inner/a.rs"), Some(b"text\n".to_vec()));
    let directory = fs::File::open(top.join("src")).expect("the directory opens");
    let short = format!("/proc/self/fd/{}/socket", directory.as_raw_fd());
    let _socket = UnixListener::bind(short).expect("the socket is bound");
    fs::create_dir_all(top.join(".git")).expect("the directory is made");
    fs::write(top.join(".git/config"), "text\n").expect("the file is written");
    let long = format!("src/{}", "a".repeat(300));
    for path in [
        "src/linked/a.rs",
        "src/inner/link.rs",
        "src/inner",
        "src/inner/missing.rs",
        "src/inner/a.rs/below",
        "src/binary",
        "src/socket",
        long.as_str(),
        ".git/config",
        ".GIT/config",
        "src/./inner/a.rs",
        "src//inner/a.rs",
    ] {
        assert_eq!(read(path), None, "{path}");
    }
    let below = top.join("src");
    assert_eq!(in_tree(&below, "inner/a.rs"), Ok(Some(b"text\n".to_vec())));
    assert_eq!(in_tree(&below, "../src/inner/a.rs"), Ok(None));
    assert_eq!(in_tree(&below, "inner/../inner/a.rs"), Ok(None));
}
