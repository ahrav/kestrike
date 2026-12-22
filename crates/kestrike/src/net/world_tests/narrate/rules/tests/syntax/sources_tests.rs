//! The reader of the corpus over a small workspace on disk: what it reads
//! outside the source root, under which key, and where it ends the read.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::super::resolve::Corpus;
use super::read_from;

const ENTRY: &str = "crates/app/benches/tool/entry.rs";
const FAR: &str = "crates/other/src/far.rs";

/// A source that raises the rule `rule`.
fn raises(rule: &str) -> String {
    format!("pub fn raise() {{ Failure::Violation(0, \"{rule}\"); }}\n")
}

/// A workspace in a directory of its own that holds `files`, each a path
/// from the workspace's root and its text: a crate `app` whose binary root
/// takes a file under its `benches` by a `path`, and through an inline
/// module with a `path` a plain module there; that file's two plain
/// children, one in each layout, and a file of the crate `other` that it
/// takes by a `path` of its own; and a file beside it that nothing
/// declares.
fn workspace(files: &[(&str, &str)]) -> PathBuf {
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "narrate-corpus", 0o700);
    let tool = "#[path = \"../../benches/tool/entry.rs\"]\nmod entry;\n\
                #[path = \"../../benches\"]\nmod held {\n    mod under;\n}\n";
    let entry = format!(
        "{}mod child;\nmod nested;\n#[path = \"../../../other/src/far.rs\"]\nmod far;\n",
        raises("entry")
    );
    let standing = [
        ("crates/app/src/lib.rs", raises("lib")),
        ("crates/app/src/bin/tool.rs", tool.to_owned()),
        (ENTRY, entry),
        ("crates/app/benches/tool/child.rs", raises("child")),
        ("crates/app/benches/tool/nested/mod.rs", raises("nested")),
        ("crates/app/benches/tool/sibling.rs", raises("sibling")),
        ("crates/app/benches/under.rs", raises("under")),
        (FAR, raises("far")),
    ];
    let planted = files.iter().map(|&(path, text)| (path, text.to_owned()));
    for (path, text) in standing.into_iter().chain(planted) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

fn read(root: &Path) -> Vec<(String, String)> {
    read_from(root, &root.join("crates/app/src"))
}

/// The words the reader ends its read of `root` with, or `None` where it
/// returns a corpus.
fn refusal(root: &Path) -> Option<String> {
    let ended = std::panic::catch_unwind(|| read(root)).err()?;
    Some(ended.downcast_ref::<String>().unwrap().clone())
}

/// The reader gives the source root's files and exactly the files that
/// the declarations name outside it, each under its one key, and the scan
/// over them finds the rule each raises, under the label its declaration
/// gives it. A reader that follows no path out of the root, that follows
/// one level alone, that looks for a followed file's child under a
/// directory of the file's name, that drops a `..` of a key, or that reads
/// a directory whole, each gives other keys or other rules.
#[test]
fn the_reader_gives_the_files_that_declarations_name_outside_the_root_and_no_other() {
    let root = workspace(&[]);
    let files = read(&root);
    fs::remove_dir_all(&root).unwrap();
    let keys: Vec<&str> = files.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "../../other/src/far.rs",
            "../benches/tool/child.rs",
            "../benches/tool/entry.rs",
            "../benches/tool/nested/mod.rs",
            "../benches/under.rs",
            "bin/tool.rs",
            "lib.rs",
        ]
    );
    let corpus = Corpus::new(&files, false);
    let labels = [
        ("../benches/tool/entry.rs", "bin/tool/entry/"),
        ("../benches/tool/child.rs", "bin/tool/entry/child/"),
        ("../benches/tool/nested/mod.rs", "bin/tool/entry/nested/"),
        ("../../other/src/far.rs", "bin/tool/entry/far/"),
        ("../benches/under.rs", "bin/tool/held/under/"),
    ];
    for (key, label) in labels {
        assert_eq!(corpus.modules[key], label, "{key}");
    }
    let report = corpus.scan();
    assert!(report.failures.is_empty(), "{report:?}");
    let rules: Vec<&str> = report.rules.iter().map(String::as_str).collect();
    assert_eq!(rules, ["child", "entry", "far", "lib", "nested", "under"]);
}

/// A path that names no file, and a path that leaves the root and names a
/// file under it again, are read under no key: the module map reports each
/// as a path with no scanned source. Two layouts of one child are both
/// read, and the map reports the ambiguity. A reader that took the second
/// key of a file under the root would give that file to two modules, and
/// one that took the first layout it met would guess.
#[test]
fn a_key_the_reader_does_not_read_and_a_child_of_two_layouts_fail_the_scan() {
    let absent = "#[path = \"../../benches/absent.rs\"]\nmod absent;\n";
    let back = "#[path = \"../../src/lib.rs\"]\nmod back;\n";
    for (tool, failure) in [
        (
            absent,
            "bin/tool.rs:2:5: module path ../benches/absent.rs has no scanned source",
        ),
        (
            back,
            "bin/tool.rs:2:5: module path ../src/lib.rs has no scanned source",
        ),
    ] {
        let root = workspace(&[("crates/app/src/bin/tool.rs", tool)]);
        let files = read(&root);
        fs::remove_dir_all(&root).unwrap();
        assert!(
            files.iter().all(|(key, _)| !key.starts_with("..")),
            "{tool}"
        );
        assert_eq!(Corpus::new(&files, false).scan().failures, [failure]);
    }
    let root = workspace(&[("crates/app/benches/tool/child/mod.rs", &raises("second"))]);
    let files = read(&root);
    fs::remove_dir_all(&root).unwrap();
    let failures = Corpus::new(&files, false).scan().failures;
    assert_eq!(
        failures,
        ["../benches/tool/entry.rs:2:5: ambiguous module file"]
    );
}

/// The reader ends its read where the corpus would differ from what the
/// build compiles and the module map would not say so: a plain
/// declaration outside the root with no file, a macro in item position of
/// a followed file, an `include!` of a followed file that climbs past
/// every `..` of the file's own key and so is joined to a file under the
/// root, a declaration under the root whose key outside it differs with
/// how its file is loaded, a link at a file or at a directory on the way,
/// and a file that is no text. A reader that passed any of them by would
/// return a corpus that the scan judges with no failure.
#[test]
fn the_reader_ends_at_what_it_cannot_hold_to_the_build() {
    let ghost = format!("{}mod ghost;\n", raises("entry"));
    let opaque = format!("{}declare!();\n", raises("entry"));
    let climbs = format!("{}include!(\"../../../loose.rs\");\n", raises("entry"));
    let loose = raises("loose");
    let loaded = "mod m {\n    #[path = \"../../benches/under.rs\"]\n    mod under;\n}\n";
    let rows: [(&[(&str, &str)], &str); 4] = [
        (
            &[(ENTRY, &ghost)],
            "../benches/tool/entry.rs:2:5: module ghost names no file outside the source root",
        ),
        (
            &[(ENTRY, &opaque)],
            "../benches/tool/entry.rs: a macro of a file outside the source root can declare a module",
        ),
        (
            &[(ENTRY, &climbs), ("crates/app/src/loose.rs", &loose)],
            "../benches/tool/entry.rs: an include of a file outside the source root names loose.rs under it",
        ),
        (
            &[("crates/app/src/part.rs", loaded)],
            "part.rs:3:9: a module path out of the source root depends on how its file is loaded",
        ),
    ];
    let ended = rows.map(|(files, _)| {
        let root = workspace(files);
        let ended = refusal(&root);
        fs::remove_dir_all(&root).unwrap();
        ended
    });
    assert_eq!(
        ended.each_ref().map(Option::as_deref),
        rows.map(|(_, ends)| Some(ends))
    );
    let root = workspace(&[]);
    let (far, held) = (root.join(FAR), root.join("crates/other/held.rs"));
    fs::rename(&far, &held).unwrap();
    symlink(&held, &far).unwrap();
    let file = refusal(&root);
    fs::remove_file(&far).unwrap();
    fs::write(&far, [0xff, 0xfe]).unwrap();
    let text = refusal(&root);
    fs::rename(&held, &far).unwrap();
    let (src, aside) = (
        root.join("crates/other/src"),
        root.join("crates/other/aside"),
    );
    fs::rename(&src, &aside).unwrap();
    symlink(&aside, &src).unwrap();
    let directory = refusal(&root);
    fs::remove_dir_all(&root).unwrap();
    let link = |at: &Path| {
        let at = at.display();
        Some(format!("../../other/src/far.rs: a symbolic link at {at}"))
    };
    assert_eq!([file, directory], [link(&far), link(&src)]);
    assert!(text.is_some_and(|text| text.contains("valid UTF-8")));
}
