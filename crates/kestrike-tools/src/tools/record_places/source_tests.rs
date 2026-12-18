use std::fs;
use std::os::unix::fs::symlink;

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
    for path in [
        "src/linked/a.rs",
        "src/inner/link.rs",
        "src/inner",
        "src/inner/missing.rs",
        "src/inner/a.rs/below",
        "src/binary",
    ] {
        assert_eq!(read(path), None, "{path}");
    }
}
