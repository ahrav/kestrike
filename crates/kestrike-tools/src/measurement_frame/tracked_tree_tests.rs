use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;

use super::{StandIns, environ, ran, repository_in, stand_ins, starts};
use crate::environ::{get, remove, set};
use crate::json::{Object, Value};
use crate::measurement_frame::{Sources, resolve, rust_declarations};
use crate::paths::tests::Scratch;
use crate::text::Text;

#[test]
fn the_stand_ins_build_and_list_under_a_directory_whose_name_needs_quoting() {
    let scratch = Scratch::new("stand-ins-path");
    let directory = scratch.0.join("it's \"q\\u\u{2028}x");
    DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("the directory is made");
    let StandIns {
        cargo,
        lister,
        log,
        places,
        lister_environ,
    } = stand_ins(&directory);
    let mut sources =
        Sources::new(directory.clone(), directory.clone(), environ()).with_cargo(cargo.into());
    let listed = rust_declarations(&mut sources, "pub fn one() {}\n").expect("the source lists");
    let rows: Vec<[String; 3]> = listed
        .iter()
        .map(|row| {
            [
                row.build().to_string(),
                row.kind().to_string(),
                row.text().to_string(),
            ]
        })
        .collect();
    assert_eq!(rows, [["production", "item", "pub fn one"]]);
    assert_eq!(starts(&log), ["cargo", "lister"]);
    let shown = directory.to_str().expect("the directory's name is UTF-8");
    let placed = fs::read_to_string(&places).expect("the working directories are recorded");
    assert_eq!(placed, format!("{shown}\n{shown}\n"));
    assert!(lister.is_file(), "the lister stands under the directory");
    let recorded = fs::read(&lister_environ).expect("the lister recorded its environment");
    assert!(
        !recorded.is_empty(),
        "the lister's environment holds a variable"
    );
}

/// Anchor matching requires the lister stand-in to preserve identifier boundaries. If the
/// stand-in truncates a name at `_`, a digit, or U+00E9, its listing lets a prefix anchor resolve.
#[test]
fn the_lister_stand_in_lists_an_item_s_whole_name_or_no_row() {
    let scratch = Scratch::new("stand-ins-name");
    let StandIns { cargo, .. } = stand_ins(&scratch.0);
    let mut sources =
        Sources::new(scratch.0.clone(), scratch.0.clone(), environ()).with_cargo(cargo.into());
    let whole = "pub fn load_v2() {}\n";
    let listed = rust_declarations(&mut sources, whole).expect("the source lists");
    let names: Vec<String> = listed.iter().map(|row| row.text().to_string()).collect();
    assert_eq!(names, ["pub fn load_v2"]);
    let target = Text::from_os(scratch.0.join("store.rs").as_os_str());
    let mut problem = |content: &str, symbol: &str| {
        let mut anchor = Object::new();
        anchor.insert("path", Value::String(Text::from("store.rs")));
        anchor.insert("symbol", Value::String(Text::from(symbol)));
        let (anchor, content) = (Value::Object(anchor), Some(content.as_bytes()));
        resolve(&mut sources, &anchor, false, content, Some(&target)).expect("the anchor is judged")
    };
    assert_eq!(problem(whole, "pub fn load_v2"), None);
    let undeclared = Some(Text::from(
        "store.rs declares no 'pub fn load' outside test items",
    ));
    for content in [whole, "pub fn load\u{e9}() {}\n"] {
        assert_eq!(problem(content, "pub fn load"), undeclared, "{content}");
    }
}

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
        get(&private, "GIT_CONFIG_VALUE_0").map(|file| file.as_os_str()),
        Some(OsStr::new("/dev/null"))
    );
    assert_eq!(
        fs::read("/dev/null").expect("the excludes file reads"),
        b"",
        "the environment names an empty excludes file"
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
