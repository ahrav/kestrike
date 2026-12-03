use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;

use super::{environ, no_ignores, ran, repository_in};
use crate::environ::{get, remove, set};
use crate::paths::tests::Scratch;

/// Git reads `$XDG_CONFIG_HOME/git/ignore` where no configuration names an excludes file, and
/// `git add --all` skips matching files. The fixture overrides Git's default with an empty excludes
/// file. Removing the override in the control makes Git skip both `lib.rs` files, confirming that
/// Git reads the private ignore file.
#[test]
fn a_planted_tree_tracks_each_file_that_the_default_ignore_file_names() {
    let home = Scratch::new("ignore-home");
    DirBuilder::new()
        .mode(0o700)
        .create(home.0.join("git"))
        .expect("the configuration directory is made");
    fs::write(home.0.join("git/ignore"), "lib.rs\n").expect("the ignore file is written");
    let mut private = environ();
    set(&mut private, "XDG_CONFIG_HOME", home.0.clone().into());
    assert_eq!(
        get(&private, "GIT_CONFIG_VALUE_0").map(|file| fs::read(file).expect("the file reads")),
        Some(Vec::new()),
        "the environment names an empty excludes file"
    );
    assert_eq!(
        get(&private, "GIT_CONFIG_VALUE_0").map(std::path::Path::new),
        Some(no_ignores())
    );
    let files: [(&str, &[u8]); 3] = [
        ("kept.rs", b"one\n"),
        ("lib.rs", b"two\n"),
        ("crate/src/lib.rs", b"three\n"),
    ];
    let planted = repository_in("ignore-tree", &files, &private);
    let listed = ran(&planted.0, &private, &["ls-files", "-z"]).stdout;
    assert_eq!(listed, b"crate/src/lib.rs\0kept.rs\0lib.rs\0");
    let mut bare = private.clone();
    for name in ["GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_CONFIG_VALUE_0"] {
        remove(&mut bare, name);
    }
    let control = repository_in("ignore-control", &files, &bare);
    let listed = ran(&control.0, &bare, &["ls-files", "-z"]).stdout;
    assert_eq!(listed, b"kept.rs\0");
}
