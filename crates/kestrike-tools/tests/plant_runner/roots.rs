//! These tests run `plant-runner roots` on a private `kestrike` fixture and check the line it prints
//! from Cargo's answer for that tree. `cargo_path` puts the parent of `CARGO`, when available, before
//! the host search path. Each row covers a spelling of the manifest or a state of the root's file.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{self, Value};

use super::repository::{claimed, host_path, write};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const CRATE: &str = "crates/kestrike";
pub(crate) const MANIFEST: &str = "[package]\nname = \"kestrike\"\nversion = \"0.1.0\"\nedition = \
                                   \"2024\"\n\n[[test]]\nname = \"net_unit\"\npath = \
                                   \"src/net_unit.rs\"\n\n# The unit tests of one module.\n[[test]]\nname \
                                   = \"failover_unit\"\npath = \"src/failover_unit.rs\"\n";
const NAME: &str = "name = \"failover_unit\"";
const PATH: &str = "path = \"src/failover_unit.rs\"";
const TABLE: &str = "[[test]]\nname = \"failover_unit\"\npath = \"src/failover_unit.rs\"\n";
const ROOT: &str = "crates/kestrike/src/failover_unit.rs";
const DEFAULT: &str = "crates/kestrike/tests/failover_unit.rs";
const MAIN: &str = "crates/kestrike/tests/failover_unit/main.rs";

/// `cargo_path` builds the child process's Cargo search path. When `CARGO` has a parent directory,
/// that directory precedes `host_path()`.
pub(crate) fn cargo_path() -> OsString {
    let mut path = OsString::new();
    let cargo = std::env::var_os("CARGO").map(PathBuf::from);
    if let Some(directory) = cargo.as_deref().and_then(Path::parent) {
        path.push(directory);
        path.push(":");
    }
    path.push(host_path());
    path
}

/// `toolchain` holds the variables rustup's `cargo` reads to find its toolchain, each as the test
/// process holds it.
pub(crate) fn toolchain() -> Vec<(OsString, OsString)> {
    ["HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN"]
        .into_iter()
        .filter_map(|name| Some((OsString::from(name), std::env::var_os(name)?)))
        .collect()
}

struct Tree {
    scratch: PathBuf,
    top: PathBuf,
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

impl Tree {
    /// `new` makes a tree whose crate holds `manifest`, a library root and the roots of the two
    /// targets [`MANIFEST`] names.
    fn new(manifest: &str) -> Self {
        let base = crate::scratch_support::scratch_root()
            .canonicalize()
            .expect("the scratch base resolves");
        let scratch = claimed(&base, "roots");
        let top = scratch.join("tree");
        write(&top.join(CRATE).join("Cargo.toml"), manifest);
        for root in ["lib.rs", "net_unit.rs", "failover_unit.rs"] {
            write(&top.join(CRATE).join("src").join(root), "mod a;\n");
        }
        write(&top.join(CRATE).join("src/a/mod.rs"), "");
        Self { scratch, top }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.top.join(relative)
    }

    fn link(&self, relative: &str, target: &str) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().expect("a link has a parent")).expect("the parent stands");
        let _ = fs::remove_file(&path);
        symlink(target, path).expect("the link is made");
    }

    /// `asked_with` runs `plant-runner roots` on the tree with `path` as `PATH` and returns the exit
    /// code, standard output and standard error.
    fn asked_with(&self, path: OsString) -> (Option<i32>, String, String) {
        let done = Command::new(BINARY)
            .arg(&self.top)
            .args(["plant-runner", "roots"])
            .arg(&self.top)
            .arg(CRATE)
            .current_dir(&self.scratch)
            .env_clear()
            .env("PATH", path)
            .envs(toolchain())
            .output()
            .expect("the tool starts");
        (
            done.status.code(),
            String::from_utf8_lossy(&done.stdout).into_owned(),
            String::from_utf8_lossy(&done.stderr).into_owned(),
        )
    }

    /// `entry` is what the tool prints for the target `failover_unit`: its root and whether a walk
    /// starts there, or `None` where the object leaves the target out.
    fn entry(&self) -> Option<(String, bool)> {
        let (code, out, err) = self.asked_with(cargo_path());
        assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
        let Ok(Value::Object(object)) = json::parse_unique(out.trim_end_matches('\n')) else {
            panic!("the tool prints one JSON object: {out}")
        };
        let net = object.get("net_unit").map(json::line);
        let expected = r#"["crates/kestrike/src/net_unit.rs", true]"#;
        assert_eq!(net.as_deref(), Some(expected), "the other target");
        match object.get("failover_unit")? {
            Value::Array(entry) => match entry.as_slice() {
                [Value::String(root), Value::Bool(starts)] => Some((root.to_string(), *starts)),
                _ => panic!("an entry is a root and a flag: {out}"),
            },
            _ => panic!("an entry is a list: {out}"),
        }
    }
}

type Files = fn(&Tree);
type FileRow<'a> = (&'a str, &'a str, Files, Option<(String, bool)>);

fn swapped(from: &str, to: &str) -> String {
    assert!(MANIFEST.contains(from), "the manifest holds {from:?}");
    MANIFEST.replace(from, to)
}

fn decided(root: &str) -> Option<(String, bool)> {
    Some((root.to_owned(), true))
}

fn undecided(root: &str) -> Option<(String, bool)> {
    Some((root.to_owned(), false))
}

#[test]
fn cargo_names_the_root_of_a_table_s_path_in_each_spelling_of_the_table() {
    let shadowed = swapped(
        "edition = \"2024\"\n",
        "edition = \"2024\"\nautotests = false\n",
    )
    .replace(PATH, "\"pa\\u0074h\" = \"src/failover_unit.rs\"");
    let inline = "test = [{ name = \"net_unit\", path = \"src/net_unit.rs\" }, { name = \
                  \"failover_unit\", path = \"src/failover_unit.rs\" }]\n\n[package]\nname = \
                  \"kestrike\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    let string = swapped(
        "[[test]]\nname = \"net_unit\"",
        "[package.metadata]\nnote = \"\"\"\n[[test]]\nname = \"failover_unit\"\npath = \
         \"src/net_unit.rs\"\n\"\"\"\n\n[[test]]\nname = \"net_unit\"",
    );
    let rows: [(&str, String); 14] = [
        ("a basic string behind a bare key", MANIFEST.to_owned()),
        (
            "a dot step",
            swapped("src/failover_unit.rs", "./src/failover_unit.rs"),
        ),
        (
            "a doubled slash",
            swapped("src/failover_unit.rs", "src//failover_unit.rs"),
        ),
        (
            "an up step inside the crate",
            swapped("src/failover_unit.rs", "src/a/../failover_unit.rs"),
        ),
        (
            "an escape in the path",
            swapped("src/failover_unit.rs", "src/failover\\u005funit.rs"),
        ),
        (
            "a quoted key",
            swapped(PATH, "\"path\" = \"src/failover_unit.rs\""),
        ),
        (
            "a quoted key with an escape, beside a default root",
            shadowed,
        ),
        (
            "a literal string as the path",
            swapped(PATH, "path = 'src/failover_unit.rs'"),
        ),
        (
            "a literal string as the name",
            swapped(NAME, "name = 'failover_unit'"),
        ),
        (
            "a comment behind the name",
            swapped(NAME, "name = \"failover_unit\" # the unit tests"),
        ),
        (
            "a name with no blanks around its sign",
            swapped(NAME, "name=\"failover_unit\""),
        ),
        (
            "an indented header",
            swapped(
                TABLE,
                "  [[test]]\n  name = \"failover_unit\"\n  path = \"src/failover_unit.rs\"\n",
            ),
        ),
        ("an inline table", inline.to_owned()),
        (
            "a string over lines above the table that holds a table of the name",
            string,
        ),
    ];
    for (name, manifest) in rows {
        let tree = Tree::new(&manifest);
        write(&tree.path(DEFAULT), "mod a {}\n");
        assert_eq!(tree.entry(), decided(ROOT), "{name}");
    }
}

#[test]
fn a_table_without_a_path_has_the_one_default_root_cargo_finds() {
    let pathless = swapped(&format!("{PATH}\n"), "");
    let tableless = swapped(TABLE, "");
    let unlisted = tableless.replace(
        "edition = \"2024\"\n",
        "edition = \"2024\"\nautotests = false\n",
    );
    let noted = swapped(PATH, "# a note\u{2028}path = \"src/net_unit.rs\"");
    let file: Files = |tree| write(&tree.path(DEFAULT), "mod a;\n");
    let main: Files = |tree| write(&tree.path(MAIN), "mod a;\n");
    let rows: [FileRow<'_>; 12] = [
        (
            "a file of the target's name",
            &pathless,
            file,
            decided(DEFAULT),
        ),
        (
            "a main.rs in a directory of the target's name",
            &pathless,
            main,
            decided(MAIN),
        ),
        ("a target with no table", &tableless, file, decided(DEFAULT)),
        (
            "a comment that holds a path behind a line separator",
            &noted,
            file,
            decided(DEFAULT),
        ),
        ("no default root", &pathless, |_| (), None),
        (
            "no table, with the discovery of tests turned off",
            &unlisted,
            file,
            None,
        ),
        (
            "two default roots",
            &pathless,
            |tree| {
                write(&tree.path(DEFAULT), "mod a;\n");
                write(&tree.path(MAIN), "mod a;\n");
            },
            None,
        ),
        (
            "two default roots of which the main.rs is a link",
            &pathless,
            |tree| {
                write(&tree.path(DEFAULT), "mod a;\n");
                tree.link(MAIN, "../../src/failover_unit.rs");
            },
            None,
        ),
        (
            "two default roots of which the file is a link",
            &pathless,
            |tree| {
                write(&tree.path(MAIN), "mod a;\n");
                tree.link(DEFAULT, "../src/failover_unit.rs");
            },
            None,
        ),
        (
            "a file beside a directory named main.rs",
            &pathless,
            |tree| {
                write(&tree.path(DEFAULT), "mod a;\n");
                write(&tree.path(MAIN).join("kept"), "");
            },
            None,
        ),
        (
            "one default root that is a link",
            &pathless,
            |tree| tree.link(DEFAULT, "../src/failover_unit.rs"),
            undecided(DEFAULT),
        ),
        (
            "one default root that is a link to no file",
            &pathless,
            |tree| tree.link(DEFAULT, "../src/absent.rs"),
            undecided(DEFAULT),
        ),
    ];
    for (name, manifest, files, expected) in rows {
        let tree = Tree::new(manifest);
        files(&tree);
        assert_eq!(tree.entry(), expected, "{name}");
    }
}

#[test]
fn a_root_that_is_no_plain_file_of_the_tree_is_named_where_it_lies_inside_and_starts_no_walk() {
    let outside = "crates/shared/root.rs";
    let long = format!("src/{}.rs", "a".repeat(300));
    let rows: [FileRow<'_>; 11] = [
        (
            "a link inside the crate",
            "src/failover_unit.rs",
            |tree| tree.link(ROOT, "a/mod.rs"),
            undecided(ROOT),
        ),
        (
            "a regular file outside the crate",
            "../shared/root.rs",
            |tree| write(&tree.path("crates/shared/root.rs"), ""),
            decided(outside),
        ),
        (
            "a link outside the crate",
            "../shared/root.rs",
            |tree| tree.link("crates/shared/root.rs", "../kestrike/src/lib.rs"),
            undecided(outside),
        ),
        (
            "an absent file outside the crate",
            "../shared/root.rs",
            |_| (),
            undecided(outside),
        ),
        (
            "a file behind a directory's link",
            "linked/failover_unit.rs",
            |tree| tree.link("crates/kestrike/linked", "src"),
            undecided("crates/kestrike/linked/failover_unit.rs"),
        ),
        (
            "a directory",
            "src/a",
            |_| (),
            undecided("crates/kestrike/src/a"),
        ),
        (
            "an absent file",
            "src/absent_unit.rs",
            |_| (),
            undecided("crates/kestrike/src/absent_unit.rs"),
        ),
        (
            "a name past the file name limit",
            &long,
            |_| (),
            undecided(&format!("crates/kestrike/{long}")),
        ),
        (
            "a path above the tree",
            "../../../elsewhere.rs",
            |_| (),
            None,
        ),
        (
            "an absolute path outside the tree",
            "/proc/self/environ",
            |_| (),
            None,
        ),
        (
            "a path that leaves the tree and names a file of it",
            "../../../tree/crates/kestrike/src/failover_unit.rs",
            |_| (),
            decided(ROOT),
        ),
    ];
    for (name, path, files, expected) in rows {
        let tree = Tree::new(&swapped("src/failover_unit.rs", path));
        files(&tree);
        assert_eq!(tree.entry(), expected, "{name}");
    }
}

#[test]
fn a_manifest_cargo_refuses_and_a_cargo_that_cannot_start_give_no_answer() {
    let nested = format!("path = {}", "[".repeat(100_000));
    let rows: [(&str, String); 8] = [
        (
            "a bare carriage return in a comment",
            swapped(PATH, "# a note\rpath = \"src/net_unit.rs\""),
        ),
        ("an unclosed header", format!("{MANIFEST}\n[[bench\n")),
        (
            "two paths in one table",
            format!("{MANIFEST}path = \"src/net_unit.rs\"\n"),
        ),
        ("a path that is a number", swapped(PATH, "path = 0")),
        ("a name that is a number", swapped(NAME, "name = 7")),
        ("two tables of one name", format!("{MANIFEST}\n{TABLE}")),
        (
            "a path nested past the reader's depth",
            swapped(PATH, &nested),
        ),
        (
            "a key taken from a workspace that the tree lacks",
            swapped("edition = \"2024\"", "edition.workspace = true"),
        ),
    ];
    for (name, manifest) in rows {
        let tree = Tree::new(&manifest);
        let (code, out, err) = tree.asked_with(cargo_path());
        assert_eq!((code, out.as_str()), (Some(1), ""), "{name}: {err}");
        let reason = "plant-runner roots: cargo metadata exited 101: ";
        assert!(
            err.starts_with(reason) && err.lines().count() == 1,
            "{name}: {err}"
        );
    }
    let tree = Tree::new(MANIFEST);
    let empty = tree.scratch.join("empty");
    fs::create_dir(&empty).expect("the empty directory is made");
    let (code, out, err) = tree.asked_with(empty.into_os_string());
    let reason = "plant-runner roots: cargo cannot be started: No such file or directory\n";
    assert_eq!((code, out.as_str(), err.as_str()), (Some(1), "", reason));
}

#[test]
fn a_tree_answers_from_its_own_manifests_under_another_workspace_s_root() {
    let tree = Tree::new(MANIFEST);
    write(
        &tree.scratch.join("Cargo.toml"),
        "[workspace]\nmembers = [\"members/*\"]\n",
    );
    assert_eq!(
        tree.entry(),
        decided(ROOT),
        "a workspace's root above the tree"
    );

    let inherited = swapped("edition = \"2024\"", "edition.workspace = true");
    let tree = Tree::new(&inherited);
    let root = "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n\n[workspace.package]\nedition = \"2024\"\n";
    write(&tree.path("Cargo.toml"), root);
    assert_eq!(
        tree.entry(),
        decided(ROOT),
        "a workspace's root at the tree's top"
    );
    let left: Vec<_> = fs::read_dir(&tree.top)
        .expect("the tree lists")
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(
        left.len(),
        2,
        "Cargo left the tree's top as it was: {left:?}"
    );
}

#[test]
fn each_target_a_stored_plant_names_has_a_root_in_this_checkout_where_a_walk_starts() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let done = Command::new(BINARY)
        .arg(&checkout)
        .args(["plant-runner", "roots"])
        .arg(&checkout)
        .arg(CRATE)
        .env_clear()
        .env("PATH", cargo_path())
        .envs(toolchain())
        .output()
        .expect("the tool starts");
    let (out, err) = (
        String::from_utf8_lossy(&done.stdout),
        String::from_utf8_lossy(&done.stderr),
    );
    assert_eq!((done.status.code(), err.as_ref()), (Some(0), ""), "{out}");
    let Ok(Value::Object(object)) = json::parse_unique(out.trim_end_matches('\n')) else {
        panic!("the tool prints one JSON object: {out}")
    };
    let mut named = 0;
    let store = checkout.join("verification/plants");
    for plant in fs::read_dir(&store).expect("the store lists").flatten() {
        let Ok(record) = fs::read_to_string(plant.path().join("plant.json")) else {
            continue;
        };
        let Ok(Value::Object(record)) = json::parse_unique(&record) else {
            panic!("{} is a JSON object", plant.path().display())
        };
        let Some(Value::String(target)) = record.get("target") else {
            continue;
        };
        named += 1;
        let Some(Value::Array(entry)) = object.get_text(target) else {
            panic!("Cargo names the target {target}: {out}")
        };
        assert_eq!(entry.get(1), Some(&Value::Bool(true)), "{target}: {out}");
    }
    assert!(named > 0, "a stored plant names a target");
}
