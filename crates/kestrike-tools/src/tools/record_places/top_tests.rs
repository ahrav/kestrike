use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::{CEILING, ceiling};
use crate::environ::Environ;
use crate::kani::top;
use crate::paths::tests::Scratch;

fn holding(value: &str) -> Environ {
    vec![(OsString::from(CEILING), OsString::from(value))]
}

#[test]
fn the_ceiling_is_the_one_the_pinned_readers_of_the_quint_lane_set() {
    assert_eq!(CEILING, top::CEILING);
    let scratch = Scratch::new("record-places");
    let plain = scratch.0.join("real/top");
    fs::create_dir_all(&plain).expect("the top is made");
    let link = scratch.0.join("link");
    symlink(&plain, &link).expect("the link is made");
    let colon = scratch.0.join("a:b/top");
    fs::create_dir_all(&colon).expect("the top is made");
    let missing = scratch.0.join("missing");
    let looped = scratch.0.join("looped");
    symlink("looped", &looped).expect("the link is made");
    let root = Path::new("/");
    for at in [plain.as_path(), &link, &colon, &missing, &looped, root] {
        for environ in [Environ::new(), holding(""), holding("/a:/b")] {
            let ours = ceiling(at, &environ);
            let theirs = top::ceiling(at, &environ);
            assert_eq!(ours, theirs, "{}: {environ:?}", at.display());
        }
    }
    let above = scratch.0.join("real").into_os_string();
    let mut listed = above.clone();
    listed.push(":/a:/b");
    assert_eq!(ceiling(&link, &holding("")), Ok(Some(above)));
    assert_eq!(ceiling(&link, &holding("/a:/b")), Ok(Some(listed)));
    assert_eq!(ceiling(root, &holding("/a")), Ok(None));
    let refused = ceiling(&colon, &Environ::new()).expect_err("the colon is refused");
    assert!(refused.contains(" holds a colon, so "), "{refused}");
    let unresolved = ceiling(&looped, &Environ::new()).expect_err("the link loops");
    assert!(unresolved.contains(" cannot be resolved: "), "{unresolved}");
}
