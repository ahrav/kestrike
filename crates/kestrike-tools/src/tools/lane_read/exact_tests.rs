use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

use super::{UNRESOLVED, exact_names};
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;

fn refused(shown: &str) -> Result<String, Stop> {
    let sentence = format!(
        "the checkout holds the name {shown}, which Cargo's dependency record cannot state: it \
         holds white space other than a space, ends in a space, or has a step that ends in a \
         backslash\n"
    );
    Err(Stop::exit(1, "").after(sentence))
}

#[test]
fn each_name_the_record_cannot_state_is_refused_at_any_depth_and_shown_escaped() {
    for (name, shown) in [
        ("limit.rs\t", r"'src/deep/limit.rs\t'"),
        ("a\nb.rs", r"'src/deep/a\nb.rs'"),
        ("limit.rs ", "'src/deep/limit.rs '"),
        ("em\u{2003}mid.rs", r"'src/deep/em\u2003mid.rs'"),
        ("end\\", r"'src/deep/end\\'"),
    ] {
        let scratch = Scratch::new("exact-names");
        let deep = scratch.0.join("src/deep");
        fs::create_dir_all(&deep).expect("the directories are made");
        fs::write(deep.join("limit.rs"), "").expect("a plain file is made");
        assert_eq!(exact_names(&scratch.0), Ok(String::new()), "{name:?}");
        fs::write(deep.join(name), "").expect("the named file is made");
        assert_eq!(exact_names(&scratch.0), refused(shown), "{name:?}");
    }
}

#[test]
fn a_name_in_the_target_or_git_directory_of_the_top_alone_is_left_out() {
    let scratch = Scratch::new("exact-names");
    for left_out in ["target/tmp/case", ".git"] {
        let place = scratch.0.join(left_out);
        fs::create_dir_all(&place).expect("the directory is made");
        fs::write(place.join("top\n"), "").expect("the named file is made");
    }
    let odd = std::ffi::OsStr::from_bytes(b"\xff.rs");
    fs::write(scratch.0.join(odd), "").expect("a name that is no UTF-8 is made");
    symlink("absent\t", scratch.0.join("link")).expect("the link is made");
    assert_eq!(exact_names(&scratch.0), Ok(String::new()));
    let inner = scratch.0.join("crates/target");
    fs::create_dir_all(&inner).expect("the directory is made");
    fs::write(inner.join("top\n"), "").expect("the named file is made");
    assert_eq!(exact_names(&scratch.0), refused(r"'crates/target/top\n'"));
}

#[test]
fn a_top_or_a_directory_below_it_that_cannot_be_listed_ends_with_its_own_status() {
    use std::os::unix::fs::PermissionsExt;
    let unlisted = |top: &std::path::Path, path: &std::path::Path| {
        let ended = exact_names(top).expect_err("the directory has no listing");
        assert_eq!((ended.code, ended.stdout.as_str()), (UNRESOLVED, ""));
        let path = path.display().to_string();
        assert!(ended.stderr.starts_with(&path), "{ended:?}");
    };
    let scratch = Scratch::new("exact-names");
    let absent = scratch.0.join("absent");
    unlisted(&absent, &absent);
    let closed = scratch.0.join("closed");
    fs::create_dir(&closed).expect("the directory is made");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let listed_by_root = fs::read_dir(&closed).is_ok();
    if !listed_by_root {
        unlisted(&scratch.0, &closed);
    }
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("the mode is set");
}
