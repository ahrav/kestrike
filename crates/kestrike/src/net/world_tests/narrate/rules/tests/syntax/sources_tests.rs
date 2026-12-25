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
/// takes a file under its `benches` by a `path`; that file's plain
/// children, one in each layout and one with a plain child of its own, and
/// a file of the crate `other` that it takes by a `path` of its own; and a
/// file beside it that nothing declares.
fn workspace(files: &[(&str, &str)]) -> PathBuf {
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "narrate-corpus", 0o700);
    let tool = "#[path = \"../../benches/tool/entry.rs\"]\nmod entry;\n";
    let entry = format!(
        "{}mod child;\nmod nested;\n#[path = \"../../../other/src/far.rs\"]\nmod far;\nmod under;\n",
        raises("entry")
    );
    let standing = [
        ("crates/app/src/lib.rs", raises("lib")),
        ("crates/app/src/bin/tool.rs", tool.to_owned()),
        (ENTRY, entry),
        ("crates/app/benches/tool/child.rs", raises("child")),
        ("crates/app/benches/tool/nested/mod.rs", raises("nested")),
        ("crates/app/benches/tool/sibling.rs", raises("sibling")),
        (
            "crates/app/benches/tool/under.rs",
            format!("{}mod deep;\n", raises("under")),
        ),
        ("crates/app/benches/tool/under/deep.rs", raises("deep")),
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

/// The corpus the reader returns for `root`, or the words it ends its
/// read with.
fn read_or_end(root: &Path) -> Result<Vec<(String, String)>, String> {
    std::panic::catch_unwind(|| read(root))
        .map_err(|ended| ended.downcast_ref::<String>().unwrap().clone())
}

/// The words the reader ends its read of `root` with, or `None` where it
/// returns a corpus.
fn refusal(root: &Path) -> Option<String> {
    read_or_end(root).err()
}

/// What the reader and the scan make of a tree: the keys outside the root
/// with their labels, an omitted file's being empty, and the scan's rules;
/// or the words the reader ends its read with.
type Judged = Result<(Vec<(String, String)>, Vec<String>), String>;

/// [`Judged`] of [`workspace`] with `planted`. The scan has no failure on
/// a corpus that the reader returns.
fn judged(planted: &[(&str, &str)]) -> Judged {
    let root = workspace(planted);
    let files = read_or_end(&root);
    fs::remove_dir_all(&root).unwrap();
    let files = files?;
    let corpus = Corpus::new(&files, false);
    let report = corpus.scan();
    assert!(report.failures.is_empty(), "{report:?}");
    let labeled = |(key, _): (String, String)| {
        let label = corpus.modules.get(&key).cloned().unwrap_or_default();
        (key, label)
    };
    let outside = files.into_iter().filter(|(key, _)| key.starts_with(".."));
    Ok((
        outside.map(labeled).collect(),
        report.rules.into_iter().collect(),
    ))
}

/// A [`Judged`] corpus of the keys `outside` the root, each with its label,
/// and of `rules`.
fn returned(outside: &[(&str, &str)], rules: &[&str]) -> Judged {
    let labeled = |&(key, label): &(&str, &str)| (key.to_owned(), label.to_owned());
    let rules = rules.iter().map(|rule| (*rule).to_owned()).collect();
    Ok((outside.iter().map(labeled).collect(), rules))
}

/// The reader gives the source root's files and exactly the files that
/// the declarations name outside it, each under its one key, and the scan
/// over them finds the rule each raises, under the label its declaration
/// gives it. A reader that follows no path out of the root, that follows
/// one level alone, that looks for a followed file's child under a
/// directory of the file's name, or for the child of a file a plain
/// declaration loads beside that file, that drops a `..` of a key, or that
/// reads a directory whole, each gives other keys or other rules.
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
            "../benches/tool/under.rs",
            "../benches/tool/under/deep.rs",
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
        ("../benches/tool/under.rs", "bin/tool/entry/under/"),
        (
            "../benches/tool/under/deep.rs",
            "bin/tool/entry/under/deep/",
        ),
    ];
    for (key, label) in labels {
        assert_eq!(corpus.modules[key], label, "{key}");
    }
    let report = corpus.scan();
    assert!(report.failures.is_empty(), "{report:?}");
    let rules: Vec<&str> = report.rules.iter().map(String::as_str).collect();
    assert_eq!(
        rules,
        ["child", "deep", "entry", "far", "lib", "nested", "under"]
    );
}

/// A path that names no file, a path that leaves the root and names a
/// file under it again, and a path that leaves the workspace are read
/// under no key: the module map reports each as a path with no scanned
/// source. Two layouts of one child are both read, and the map reports the
/// ambiguity. A reader that took the second key of a file under the root
/// would give that file to two
/// modules, one that took the first layout it met would guess, and one
/// that read above the workspace would read under a key that names no
/// such file.
#[test]
fn a_key_the_reader_does_not_read_and_a_child_of_two_layouts_fail_the_scan() {
    const TOOL: &str = "crates/app/src/bin/tool.rs";
    let absent = "#[path = \"../../benches/absent.rs\"]\nmod absent;\n";
    let back = "#[path = \"../../src/lib.rs\"]\nmod back;\n";
    let above = "#[path = \"../../../../../top.rs\"]\nmod top;\n";
    let top = raises("top");
    let rows: [(&[(&str, &str)], &str); 3] = [
        (
            &[(TOOL, absent)],
            "bin/tool.rs:2:5: module path ../benches/absent.rs has no scanned source",
        ),
        (
            &[(TOOL, back)],
            "bin/tool.rs:2:5: module path ../src/lib.rs has no scanned source",
        ),
        (
            &[(TOOL, above), ("top.rs", &top)],
            "bin/tool.rs:2:5: module path ../../../../top.rs has no scanned source",
        ),
    ];
    for (planted, failure) in rows {
        let root = workspace(planted);
        let files = read(&root);
        fs::remove_dir_all(&root).unwrap();
        assert!(
            files.iter().all(|(key, _)| !key.starts_with("..")),
            "{failure}"
        );
        assert_eq!(Corpus::new(&files, false).scan().failures, [failure]);
    }
    let failures = |planted: &[(&str, &str)], crates: &str| {
        let root = workspace(planted);
        let files = read_from(&root.join(crates), &root.join("crates/app/src"));
        fs::remove_dir_all(&root).unwrap();
        Corpus::new(&files, false).scan().failures
    };
    assert_eq!(
        failures(&[], "crates/app"),
        ["../benches/tool/entry.rs:5:5: module path ../../other/src/far.rs has no scanned source"]
    );
    let second = raises("second");
    assert_eq!(
        failures(&[("crates/app/benches/tool/child/mod.rs", &second)], ""),
        ["../benches/tool/entry.rs:2:5: ambiguous module file"]
    );
}

/// The reader ends its read where the corpus would differ from what the
/// build compiles and the module map would not say so: a plain
/// declaration outside the root with no file, gated on `test` or not; a
/// macro of a followed file that can declare a module, in item position,
/// with a `mod` in its input, or by a definition that writes the `mod`
/// and is called inside a function, where the call's input writes none;
/// each `include!` of a followed file that
/// the scan records, whatever its key: one that climbs past every `..` of
/// the file's own key and so is joined to a file under the root, one of a
/// file beside it, one of a file that a declaration of the same file
/// names, and one of a file that a declaration in a dead file alone names,
/// which stands in no corpus; a declaration under the root
/// whose key outside it differs with how its file is loaded, in a source
/// that spells the attribute with a space; an inline module of a file
/// under the root whose `path` takes its children from outside it, where a
/// macro beside its plain child can declare a file that no key names, one
/// whose `path` is absolute, with a macro alone below it, and one below an
/// inline module with no `path`, in a file that the root loads by a
/// `path`, whose children stand outside the root only under that lookup; a
/// file outside the root that one declaration loads by a `path` and
/// another, under the other side of a `cfg`, by its name; a path out of
/// the root that writes a `..` behind a name, past a directory that no
/// key names, in its own `path` and behind the name of an inline module
/// around it; a declaration `mod r#mod;` of a followed file, whose flat
/// file has its child under `mod/` where the module map would take the
/// file beside it; a plain declaration outside every `test` gate whose
/// file the corpus filter omits by its name; a declaration whose key
/// stands outside the root in a file under the root that the filter
/// omits, which the scan would pass unread with the file it names; a path
/// out of the root whose raw literal holds a line break written as CR LF,
/// under a feature's gate, where a file stands at that name and at the
/// name with LF alone, which the compiler reads; a declaration inside an
/// inline module of a followed file's child, in a function's block, with
/// a `path` of its own and with one on an inline module around it, where
/// a file stands under the directory of the
/// child's name, which the module map reads, and under the directory
/// beside the child, which the compiler reads; a link at a file or at a
/// directory on the way, at the package's directory, which a key that
/// leaves the package does not name, and at the first directory below the
/// workspace's root, which a key to a file at that root does not name;
/// and a file that is no text. A reader
/// that passed any of them by would return a corpus. The scan judges that
/// corpus with no failure for each but three: for the include of a file
/// beside the followed one, of a file that the same file declares and of
/// a file that a dead file alone declares, the module map fails with a
/// text of its own, and the
/// reader ends at every recorded include by one rule. A reader that ended
/// only at an include joined to a file under the root returns a corpus
/// for the last three includes, one that read a macro's definition as
/// declaring nothing returns one for the definition, one that asked of an
/// inline module under the lookup by name alone returns one for the module
/// below the pathless one, and one that held the directories from the
/// second on returns one for a link at the first.
#[test]
fn the_reader_ends_at_what_it_cannot_hold_to_the_build() {
    let ghost = format!("{}mod ghost;\n", raises("entry"));
    let gated = format!("{}#[cfg(test)]\nmod ghost;\n", raises("entry"));
    let opaque = format!("{}declare!();\n", raises("entry"));
    let hidden = format!(
        "{}fn f() {{ declare! {{ mod hidden; }} }}\n",
        raises("entry")
    );
    let defined = format!(
        "{}macro_rules! declare {{ ($name:ident) => {{ mod $name; }} }}\nfn f() {{ declare!(hidden); }}\n",
        raises("entry")
    );
    let climbs = format!("{}include!(\"../../../loose.rs\");\n", raises("entry"));
    let loose = raises("loose");
    let included = format!("{}include!(\"sibling.rs\");\n", raises("entry"));
    let declared = format!("mod sibling;\n{included}");
    // A file that no build reads declares the included file, which stands in no corpus.
    let dead = "#[cfg(any())]\nmod off;\n#[path = \"../benches/f.rs\"]\nmod f;\n";
    let off = "#[path = \"../benches/k.rs\"]\nmod k;\n";
    let includes = format!("{}include!(\"k.rs\");\n", raises("f"));
    let kept = raises("k");
    let loaded = "mod m {\n    #[ path = \"../../benches/under.rs\" ]\n    mod under;\n}\n";
    let held =
        "#[path = \"../../benches\"]\nmod held {\n    mod kept;\n    declare! { mod hidden; }\n}\n";
    let kept_below = raises("kept");
    let past_inline = format!(
        "{}mod inner {{\n    #[path = \"../sibling.rs\"]\n    mod sibling;\n}}\n",
        raises("entry")
    );
    let rooted = "#[path = \"/benches\"]\nmod held {\n    declare! { mod hidden; }\n}\n";
    let below = "mod outer {\n    #[path = \"../..\"]\n    mod held {\n        declare! { mod hidden; }\n    }\n}\n";
    let by_path = format!("{}#[path = \"part.rs\"]\nmod part;\n", raises("lib"));
    let ungated = format!("{}mod tests;\n", raises("entry"));
    let omitted = raises("tests");
    // A file under the root that the corpus filter omits, and that no gate
    // holds out of a build, takes a file outside the root.
    let leaving = "#[path = \"../../benches/x.rs\"]\nmod x;\n";
    let taken = raises("x");
    let broken =
        "#[cfg(feature = \"measure\")]\n#[path = r\"../../benches/ca\r\nse.rs\"]\nmod case;\n";
    let case = raises("case");
    let parted = format!("{}mod part;\n", raises("entry"));
    let blocked = "fn f() {\n    mod m {\n        #[path = \"x.rs\"]\n        mod x;\n    }\n}\n";
    let (first, second) = (raises("first"), raises("second"));
    let around = "fn f() {\n    mod m {\n        #[path = \"d\"]\n        mod n {\n            mod x;\n        }\n    }\n}\n";
    let nested =
        "a `path` on the way to a module inside an inline module of a file outside the source root";
    let raw = format!("{}mod r#mod;\n", raises("entry"));
    let flat = format!("{}mod leaf;\n", raises("flat"));
    let leaf = raises("leaf");
    let behind = format!(
        "{}#[path = \"nested/../sibling.rs\"]\nmod sibling;\n",
        raises("entry")
    );
    let both = format!(
        "{}#[cfg(unix)]\n#[path = \"child.rs\"]\nmod child;\n#[cfg(not(unix))]\nmod child;\n",
        raises("entry")
    );
    let macros =
        "../benches/tool/entry.rs: a macro of a file outside the source root can declare a module";
    let rows: [(&[(&str, &str)], &str); 22] = [
        (
            &[(ENTRY, &ghost)],
            "../benches/tool/entry.rs:2:5: module ghost names no file outside the source root",
        ),
        (
            &[(ENTRY, &gated)],
            "../benches/tool/entry.rs:3:5: module ghost names no file outside the source root",
        ),
        (&[(ENTRY, &opaque)], macros),
        (&[(ENTRY, &hidden)], macros),
        (&[(ENTRY, &defined)], macros),
        (
            &[(ENTRY, &climbs), ("crates/app/src/loose.rs", &loose)],
            "../benches/tool/entry.rs: a file outside the source root holds an include, of loose.rs",
        ),
        (
            &[(ENTRY, &included)],
            "../benches/tool/entry.rs: a file outside the source root holds an include, of ../benches/tool/sibling.rs",
        ),
        (
            &[(ENTRY, &declared)],
            "../benches/tool/entry.rs: a file outside the source root holds an include, of ../benches/tool/sibling.rs",
        ),
        (
            &[
                ("crates/app/src/lib.rs", dead),
                ("crates/app/src/off.rs", off),
                ("crates/app/benches/f.rs", &includes),
                ("crates/app/benches/k.rs", &kept),
            ],
            "../benches/f.rs: a file outside the source root holds an include, of ../benches/k.rs",
        ),
        (
            &[("crates/app/src/part.rs", loaded)],
            "part.rs:3:9: a module path out of the source root depends on how its file is loaded",
        ),
        (
            &[
                ("crates/app/src/bin/tool.rs", held),
                ("crates/app/benches/kept.rs", &kept_below),
            ],
            "bin/tool.rs:2:5: an inline module of a file under the source root takes its children from outside it",
        ),
        (
            &[("crates/app/src/bin/tool.rs", rooted)],
            "bin/tool.rs:2:5: an inline module of a file under the source root takes its children from outside it",
        ),
        (
            &[
                ("crates/app/src/lib.rs", &by_path),
                ("crates/app/src/part.rs", below),
            ],
            "part.rs:3:9: an inline module of a file under the source root takes its children from outside it",
        ),
        (
            &[(ENTRY, &both)],
            "../benches/tool/child.rs: a file outside the source root is loaded both by a `path` and by its name",
        ),
        (
            &[(ENTRY, &behind)],
            "../benches/tool/entry.rs:3:5: a module path out of the source root holds a `..` behind a name",
        ),
        (
            &[(ENTRY, &past_inline)],
            "../benches/tool/entry.rs:4:9: a module path out of the source root holds a `..` behind a name",
        ),
        (
            &[
                (ENTRY, &raw),
                ("crates/app/benches/tool/mod.rs", &flat),
                ("crates/app/benches/tool/leaf.rs", &leaf),
                ("crates/app/benches/tool/mod/leaf.rs", &leaf),
            ],
            "../benches/tool/entry.rs: a file outside the source root declares `mod r#mod;`",
        ),
        (
            &[
                (ENTRY, &ungated),
                ("crates/app/benches/tool/tests.rs", &omitted),
            ],
            "../benches/tool/entry.rs:2:5: module tests names ../benches/tool/tests.rs, which the corpus filter omits, outside a `test` gate",
        ),
        (
            &[
                ("crates/app/src/a.rs", "mod tests;\n"),
                ("crates/app/src/a/tests.rs", leaving),
                ("crates/app/benches/x.rs", &taken),
            ],
            "a/tests.rs:2:5: a file that the corpus filter omits names a module outside the source root",
        ),
        (
            &[
                ("crates/app/src/bin/tool.rs", broken),
                ("crates/app/benches/ca\r\nse.rs", &case),
                ("crates/app/benches/ca\nse.rs", &case),
            ],
            "bin/tool.rs:4:5: a module path out of the source root holds a control character",
        ),
        (
            &[
                (ENTRY, &parted),
                ("crates/app/benches/tool/part.rs", blocked),
                ("crates/app/benches/tool/part/m/x.rs", &first),
                ("crates/app/benches/tool/m/x.rs", &second),
            ],
            &format!("../benches/tool/part.rs:4:13: {nested}"),
        ),
        (
            &[
                (ENTRY, &parted),
                ("crates/app/benches/tool/part.rs", around),
                ("crates/app/benches/tool/part/m/d/x.rs", &first),
                ("crates/app/benches/tool/m/d/x.rs", &second),
            ],
            &format!("../benches/tool/part.rs:5:17: {nested}"),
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
    // Under a `test` gate the same declaration is the followed file's own
    // test module, which the corpus filter omits as it does under the root:
    // a reader that ended at every omitted key would refuse it, and one that
    // followed the declarations of the omitted file would end at its
    // child, which names no file.
    let gated_tests = format!("{}#[cfg(test)]\nmod tests;\n", raises("entry"));
    let helped = format!("{}mod helper;\n", raises("tests"));
    let root = workspace(&[
        (ENTRY, &gated_tests),
        ("crates/app/benches/tool/tests.rs", &helped),
    ]);
    let gated_end = refusal(&root);
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(gated_end, None);
    // A declaration that no build compiles is not followed: a reader that
    // followed it would end at a module with no file.
    let unbuilt = format!("{}#[cfg(any())]\nmod ghost;\n", raises("entry"));
    let root = workspace(&[(ENTRY, &unbuilt)]);
    let unbuilt_end = refusal(&root);
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(unbuilt_end, None);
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
    // A link at the package's directory, which a key that leaves the package
    // does not name: the compiler applies the path's `..` to the link's
    // target. A reader that held the key's own directories alone returns a
    // corpus for this tree.
    let leaves = "#[path = \"../../../other/src/far.rs\"]\nmod far;\n";
    let root = workspace(&[("crates/app/src/bin/tool.rs", leaves)]);
    let (app, aside) = (root.join("crates/app"), root.join("crates/aside"));
    fs::rename(&app, &aside).unwrap();
    symlink(&aside, &app).unwrap();
    let package = refusal(&root);
    fs::remove_dir_all(&root).unwrap();
    let app = app.display();
    assert_eq!(
        package,
        Some(format!(
            "{app}: a symbolic link on the way to the source root"
        ))
    );
    // A link at the first directory below the workspace's root, which a key
    // to a file at that root does not name either: the compiler reads the
    // file beside the link's target. A reader that held the directories
    // from the second on returns a corpus with the file at the root.
    let top = raises("top");
    let to_root = "#[path = \"../../../../top.rs\"]\nmod top;\n";
    let root = workspace(&[("crates/app/src/bin/tool.rs", to_root), ("top.rs", &top)]);
    let (crates, aside) = (root.join("crates"), root.join("aside/crates"));
    fs::create_dir(root.join("aside")).unwrap();
    fs::rename(&crates, &aside).unwrap();
    symlink(&aside, &crates).unwrap();
    let first = refusal(&root);
    fs::remove_dir_all(&root).unwrap();
    let crates = crates.display();
    assert_eq!(
        first,
        Some(format!(
            "{crates}: a symbolic link on the way to the source root"
        ))
    );
}

/// A source under the root that the module map proves dead, one that a
/// known-false declaration alone reaches, asks nothing of the reader. Its
/// declaration out of the root is not followed, so the file it names
/// stands in no corpus and that file's plain child with no file ends no
/// read; its inline module that takes its children from outside the root
/// ends no read; and its `path` gives no lookup mode to a file that a live
/// plain declaration loads, which is read and labeled by that declaration.
/// Each corpus holds the files outside the root that the live declarations
/// name and the rules that a build compiles, and the scan judges it with
/// no failure. The reader still follows a holder under a `cfg` that the
/// scan cannot decide, and a holder that a live declaration reaches beside
/// the known-false one, to the child with no file; and a file that a live
/// declaration loads beside the dead holder's still ends the read at its
/// own child with no file.
///
/// A reader that asked a dead holder ends its read at each of the first
/// three trees, and one that left the dead holder's declarations unfollowed
/// and still judged them ends at the second. One that took an undecided
/// `cfg` as false, one that took a holder as dead by one known-false
/// declaration of it, and one that left out each file a dead holder names
/// each return a corpus for one of the last three.
#[test]
fn a_source_that_no_build_compiles_asks_nothing_of_the_reader() {
    const LIB: &str = "crates/app/src/lib.rs";
    const OFF: &str = "crates/app/src/off.rs";
    const TOOL: &str = "crates/app/src/bin/tool.rs";
    const LEAF: &str = "crates/app/benches/dead/leaf.rs";
    const SHARED: &str = "crates/app/benches/tool/shared.rs";
    const MAIN: &str = "fn main() {}\n";
    let unbuilt = format!("{}#[cfg(any())]\nmod off;\n", raises("lib"));
    let undecided = format!("{}#[cfg(feature = \"extra\")]\nmod off;\n", raises("lib"));
    let to_leaf = "#[path = \"../benches/dead/leaf.rs\"]\nmod leaf;\n";
    let to_shared = "#[path = \"../benches/tool/shared.rs\"]\nmod shared;\n";
    let held = "#[path = \"../benches\"]\nmod held {\n    mod kept;\n}\n";
    let kept = raises("kept");
    let leaf = format!("{}mod absent;\n", raises("leaf"));
    let entry = format!("{}mod shared;\n", raises("entry"));
    let shared = raises("shared");
    let lacking = format!("{}mod absent;\n", raises("shared"));
    // A second declaration of the holder, in the binary's root, that every build compiles.
    let again = "#[path = \"../off.rs\"]\nmod off;\nfn main() {}\n";
    let absent = |file: &str| -> Judged {
        Err(format!(
            "{file}:2:5: module absent names no file outside the source root"
        ))
    };
    let rows: [(&[(&str, &str)], Judged); 6] = [
        (
            &[(LIB, &unbuilt), (OFF, to_leaf), (LEAF, &leaf), (TOOL, MAIN)],
            returned(&[], &["lib"]),
        ),
        (
            &[
                (LIB, &unbuilt),
                (OFF, held),
                ("crates/app/benches/kept.rs", &kept),
                (TOOL, MAIN),
            ],
            returned(&[], &["lib"]),
        ),
        (
            &[
                (LIB, &unbuilt),
                (OFF, to_shared),
                (ENTRY, &entry),
                (SHARED, &shared),
            ],
            returned(
                &[
                    ("../benches/tool/entry.rs", "bin/tool/entry/"),
                    ("../benches/tool/shared.rs", "bin/tool/entry/shared/"),
                ],
                &["entry", "lib", "shared"],
            ),
        ),
        (
            &[
                (LIB, &undecided),
                (OFF, to_leaf),
                (LEAF, &leaf),
                (TOOL, MAIN),
            ],
            absent("../benches/dead/leaf.rs"),
        ),
        (
            &[
                (LIB, &unbuilt),
                (OFF, to_leaf),
                (LEAF, &leaf),
                (TOOL, again),
            ],
            absent("../benches/dead/leaf.rs"),
        ),
        (
            &[
                (LIB, &unbuilt),
                (OFF, to_shared),
                (ENTRY, &entry),
                (SHARED, &lacking),
            ],
            absent("../benches/tool/shared.rs"),
        ),
    ];
    let found = rows.each_ref().map(|(planted, _)| judged(planted));
    assert_eq!(found, rows.map(|(_, judged)| judged));
}

/// The reader ends its read where the module map over the root did not
/// settle its dead routes, since the sources such a map drops are not
/// proved dead. In this tree the dead set never holds. The root declares
/// `a` under a known-false `cfg` and `x` by its name; `a.rs` takes `x.rs`
/// by a `path` and, first in the map's order, owns it while `a.rs` is
/// live; `x.rs` declares `c`, which names `x/c.rs` only where `x.rs` is
/// loaded by its name; a known-false declaration of the root names
/// `x/c.rs` too; and `x/c.rs` includes `a.rs`. So `x/c.rs` is dead while
/// `a.rs` owns `x.rs`, `a.rs` is dead while no live file includes it, and
/// `x/c.rs` is live again once the root owns `x.rs`: the dead set goes
/// from none to `x/c.rs`, to all three, to `a.rs` and `x/c.rs`, to `a.rs`
/// and to none again. The scan's own corpus of these sources records that
/// failure, and the reader ends at it by its own text. A reader that took
/// the last round's set as proved returns a corpus.
#[test]
fn the_reader_ends_where_the_map_over_the_root_does_not_settle() {
    let lib = format!(
        "{}#[cfg(any())]\nmod a;\nmod x;\n#[cfg(any())]\n#[path = \"x/c.rs\"]\nmod c;\n",
        raises("lib")
    );
    let planted: [(&str, &str); 5] = [
        ("crates/app/src/lib.rs", &lib),
        ("crates/app/src/a.rs", "#[path = \"x.rs\"]\nmod x;\n"),
        ("crates/app/src/x.rs", "mod c;\n"),
        ("crates/app/src/x/c.rs", "include!(\"../a.rs\");\n"),
        ("crates/app/src/bin/tool.rs", "fn main() {}\n"),
    ];
    let root = workspace(&planted);
    let sources = super::read_within(&root.join("crates/app/src"));
    fs::remove_dir_all(&root).unwrap();
    let failures = Corpus::new(&sources, false).scan().failures;
    assert!(
        failures.contains(&"dead module routes did not stabilize".to_owned()),
        "{failures:?}"
    );
    assert_eq!(
        judged(&planted),
        Err(
            "the module map over the 5 sources of the source root did not settle its dead routes"
                .to_owned()
        )
    );
}

/// A `test` gate on a declaration holds for the file it loads and for each
/// file loaded below that one. A followed file declares a helper under
/// `#[cfg(test)]`, and a plain `mod tests;`, in the helper or in a module
/// that the helper declares, names a file that the corpus filter omits:
/// builds with `test` alone compile it, and the reader returns a corpus
/// that holds each file read, the omitted one under no label. Where a
/// second declaration loads the helper outside every `test` gate, a build
/// without `test` compiles that `mod tests;`, and the reader ends its read
/// at it, whichever of the two declarations stands last in the file and
/// so whichever load the reader meets first.
///
/// A reader that held a declaration's own gates alone ends its read at
/// the first two trees, and one that carried a gate one load down ends at
/// the second. One that took the gate of a file's first load for each
/// later load returns a corpus where it meets the gated load first, and
/// one that took a gate from one load where another stands outside every
/// gate returns a corpus where it meets the ungated load first; the two
/// orders of the declarations hold the case to no order of the reader's
/// own. One that asked the helper again at its ungated load, and not the
/// module below it, returns a corpus for the fifth tree.
#[test]
fn a_test_gate_on_a_load_holds_for_each_file_below_it() {
    const HELPER: &str = "crates/app/benches/tool/helper.rs";
    const CASES: &str = "crates/app/benches/tool/helper/tests.rs";
    const INNER: &str = "crates/app/benches/tool/helper/inner.rs";
    const DEEP: &str = "crates/app/benches/tool/helper/inner/tests.rs";
    let gated = format!("{}#[cfg(test)]\nmod helper;\n", raises("entry"));
    let both = |first: &str, second: &str| {
        format!(
            "{}#[cfg({first})]\nmod helper;\n#[cfg({second})]\nmod helper;\n",
            raises("entry")
        )
    };
    let (gated_first, gated_last) = (both("test", "not(test)"), both("not(test)", "test"));
    let tested = format!("{}mod tests;\n", raises("helper"));
    let parent = format!("{}mod inner;\n", raises("helper"));
    let inner = format!("{}mod tests;\n", raises("inner"));
    let cases = raises("tests");
    let ungated = |file: &str, omitted: &str| -> Judged {
        Err(format!(
            "{file}:2:5: module tests names {omitted}, which the corpus filter omits, outside a `test` gate"
        ))
    };
    let shallow = || {
        ungated(
            "../benches/tool/helper.rs",
            "../benches/tool/helper/tests.rs",
        )
    };
    let deep = || {
        ungated(
            "../benches/tool/helper/inner.rs",
            "../benches/tool/helper/inner/tests.rs",
        )
    };
    let rows: [(&[(&str, &str)], Judged); 6] = [
        (
            &[(ENTRY, &gated), (HELPER, &tested), (CASES, &cases)],
            returned(
                &[
                    ("../benches/tool/entry.rs", "bin/tool/entry/"),
                    ("../benches/tool/helper.rs", "bin/tool/entry/helper/"),
                    ("../benches/tool/helper/tests.rs", ""),
                ],
                &["entry", "helper", "lib"],
            ),
        ),
        (
            &[
                (ENTRY, &gated),
                (HELPER, &parent),
                (INNER, &inner),
                (DEEP, &cases),
            ],
            returned(
                &[
                    ("../benches/tool/entry.rs", "bin/tool/entry/"),
                    ("../benches/tool/helper.rs", "bin/tool/entry/helper/"),
                    (
                        "../benches/tool/helper/inner.rs",
                        "bin/tool/entry/helper/inner/",
                    ),
                    ("../benches/tool/helper/inner/tests.rs", ""),
                ],
                &["entry", "helper", "inner", "lib"],
            ),
        ),
        (
            &[(ENTRY, &gated_last), (HELPER, &tested), (CASES, &cases)],
            shallow(),
        ),
        (
            &[(ENTRY, &gated_first), (HELPER, &tested), (CASES, &cases)],
            shallow(),
        ),
        (
            &[
                (ENTRY, &gated_last),
                (HELPER, &parent),
                (INNER, &inner),
                (DEEP, &cases),
            ],
            deep(),
        ),
        (
            &[
                (ENTRY, &gated_first),
                (HELPER, &parent),
                (INNER, &inner),
                (DEEP, &cases),
            ],
            deep(),
        ),
    ];
    let found = rows.each_ref().map(|(planted, _)| judged(planted));
    assert_eq!(found, rows.map(|(_, judged)| judged));
}

/// The reader holds a file outside the root to the bound of one source,
/// four mebibytes as the shared walk holds a source under the root, and to
/// a regular file. A file of the bound's length is read whole, one a byte
/// longer ends the read, and so does a directory at a file's key. A reader
/// with no bound, or with a bound it does not enforce, hands the scan a
/// source cut at that length; one that passed a directory by would leave
/// the module map a path with no scanned source in the cause's place.
#[test]
fn the_reader_holds_a_file_outside_the_root_to_the_bound_and_to_a_regular_file() {
    const BOUND: usize = 4 << 20;
    const KEY: &str = "../../other/src/far.rs";
    let sized = |len: usize| format!("//{}", "x".repeat(len - 2));
    let root = workspace(&[(FAR, &sized(BOUND))]);
    let files = read(&root);
    let whole = files.iter().find(|(key, _)| key == KEY).unwrap().1.len();
    fs::write(root.join(FAR), sized(BOUND + 1)).unwrap();
    let above = refusal(&root);
    fs::remove_file(root.join(FAR)).unwrap();
    fs::create_dir(root.join(FAR)).unwrap();
    let directory = refusal(&root);
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(whole, BOUND);
    assert_eq!(
        [above, directory],
        [
            Some(format!("{KEY}: 4194305 bytes, above 4194304")),
            Some(format!("{KEY}: no regular file"))
        ]
    );
}
