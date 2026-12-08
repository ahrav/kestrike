//! These tests run `plant-runner roots` on a private `kestrike` fixture and check the line it prints
//! from Cargo's answer for that tree.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{self, Value};

use super::repository::{claimed, executable, host_path, write};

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

pub(crate) fn pinned_cargo() -> PathBuf {
    if let Some(cargo) = std::env::var_os("CARGO") {
        return PathBuf::from(cargo);
    }
    let host = host_path();
    let found = std::env::split_paths(&host)
        .map(|entry| entry.join("cargo"))
        .find(|cargo| cargo.is_file());
    found.expect("the host's PATH holds a cargo")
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

fn finished(command: &mut Command) -> (Option<i32>, String, String) {
    let done = command.output().expect("the tool starts");
    (
        done.status.code(),
        String::from_utf8_lossy(&done.stdout).into_owned(),
        String::from_utf8_lossy(&done.stderr).into_owned(),
    )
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
        Self::placed(manifest, "tree")
    }

    /// `placed` is [`Tree::new`] with the tree at the relative path `at` of the scratch directory.
    fn placed(manifest: &str, at: &str) -> Self {
        let base = crate::scratch_support::scratch_root()
            .canonicalize()
            .expect("the scratch base resolves");
        let scratch = claimed(&base, "roots");
        let top = scratch.join(at);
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

    /// `tool` configures `plant-runner roots` for the tree and `krate`, with a working directory of
    /// the scratch directory and `path` as `PATH`.
    fn tool(&self, path: OsString, krate: &str) -> Command {
        self.tool_of(pinned_cargo().as_os_str(), path, krate)
    }

    fn tool_of(&self, cargo: &OsStr, path: OsString, krate: &str) -> Command {
        self.tool_at(cargo, path, &self.top, krate)
    }

    /// `tool_on` is [`Tree::tool`] for the tree `top`, a directory of the scratch directory, with
    /// the host's `PATH`.
    fn tool_on(&self, top: &Path, krate: &str) -> Command {
        self.tool_at(pinned_cargo().as_os_str(), host_path(), top, krate)
    }

    fn tool_at(&self, cargo: &OsStr, path: OsString, top: &Path, krate: &str) -> Command {
        let mut named = OsString::from("--cargo=");
        named.push(cargo);
        let mut command = Command::new(BINARY);
        command
            .arg(&self.top)
            .args(["plant-runner", "roots"])
            .arg(named)
            .arg(top)
            .arg(krate)
            .current_dir(&self.scratch)
            .env_clear()
            .env("PATH", path)
            .envs(toolchain());
        command
    }

    /// `asked_with` runs `plant-runner roots` on the tree with `path` as `PATH` and returns the exit
    /// code, standard output and standard error.
    fn asked_with(&self, path: OsString) -> (Option<i32>, String, String) {
        finished(&mut self.tool(path, CRATE))
    }

    /// `entry` is what the tool prints for the target `failover_unit`: its root and whether a walk
    /// starts there, or `None` where the object leaves the target out.
    fn entry(&self) -> Option<(String, bool)> {
        let (code, out, err) = self.asked_with(host_path());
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
        let (code, out, err) = tree.asked_with(host_path());
        assert_eq!((code, out.as_str()), (Some(1), ""), "{name}: {err}");
        let reason = "plant-runner roots: cargo metadata exited 101: ";
        assert!(
            err.starts_with(reason) && err.lines().count() == 1,
            "{name}: {err}"
        );
    }
    let tree = Tree::new(MANIFEST);
    let absent = tree.scratch.join("absent-cargo");
    for (cargo, reason) in [
        (
            OsStr::new(""),
            "plant-runner roots: the caller names no Cargo\n",
        ),
        (
            absent.as_os_str(),
            "plant-runner roots: cargo cannot be started: No such file or directory\n",
        ),
    ] {
        let (code, out, err) = finished(&mut tree.tool_of(cargo, host_path(), CRATE));
        assert_eq!((code, out.as_str(), err.as_str()), (Some(1), "", reason));
    }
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

/// `stored_targets` reads the checkout's plant store and returns the `target` of each record that
/// names one. `stored_targets` skips entries with a missing `plant.json` and panics if a record
/// fails to parse as a JSON object or contains a non-string `target`.
fn stored_targets(checkout: &Path) -> Vec<String> {
    let mut named = Vec::new();
    let store = checkout.join("verification/plants");
    for plant in fs::read_dir(&store).expect("the store lists") {
        let record = plant
            .expect("the store's entry reads")
            .path()
            .join("plant.json");
        let text = match fs::read_to_string(&record) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => continue,
            Err(error) => panic!("{}: {error}", record.display()),
        };
        let Ok(Value::Object(held)) = json::parse_unique(&text) else {
            panic!("{} is a JSON object", record.display())
        };
        match held.get("target") {
            None => {}
            Some(Value::String(target)) => named.push(target.to_string()),
            Some(_) => panic!("{} names a target that is a string", record.display()),
        }
    }
    assert!(!named.is_empty(), "a stored plant names a target");
    named
}

/// `started_roots` asks the tool about `tree` and returns the root of each target of `targets`. It
/// panics for a target that the answer leaves out or marks as no start of a walk.
fn started_roots(tree: &Path, targets: &[String]) -> Vec<String> {
    let mut named = OsString::from("--cargo=");
    named.push(pinned_cargo());
    let mut command = Command::new(BINARY);
    command
        .arg(tree)
        .args(["plant-runner", "roots"])
        .arg(named)
        .arg(tree)
        .arg(CRATE)
        .env_clear()
        .env("PATH", host_path())
        .envs(toolchain());
    let (code, out, err) = finished(&mut command);
    assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
    let Ok(Value::Object(object)) = json::parse_unique(out.trim_end_matches('\n')) else {
        panic!("the tool prints one JSON object: {out}")
    };
    let root = |target: &String| match object.get(target) {
        Some(Value::Array(entry)) => match entry.as_slice() {
            [Value::String(root), Value::Bool(true)] => root.to_string(),
            _ => panic!("a walk starts at the root of {target}: {out}"),
        },
        _ => panic!("Cargo names the target {target}: {out}"),
    };
    targets.iter().map(root).collect()
}

#[test]
fn each_target_a_stored_plant_names_has_a_root_in_this_checkout_where_a_walk_starts() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let targets = stored_targets(&checkout);
    assert_eq!(started_roots(&checkout, &targets).len(), targets.len());
}

#[test]
fn each_target_a_stored_plant_names_has_a_root_in_this_crate_extracted_alone() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let targets = stored_targets(&checkout);
    let manifest = fs::read_to_string(checkout.join(CRATE).join("Cargo.toml"))
        .expect("the crate's manifest reads");
    let roots = started_roots(&checkout, &targets);
    let alone = Tree::new(&manifest);
    fs::remove_dir_all(alone.path(CRATE).join("src")).expect("the fixture's sources go");
    for root in &roots {
        assert!(
            Path::new(root).starts_with(CRATE),
            "{root} lies in the crate"
        );
        let copy = alone.path(root);
        fs::create_dir_all(copy.parent().expect("a root has a parent")).expect("the parent stands");
        fs::copy(checkout.join(root), copy).expect("the checkout's root is copied");
    }
    assert_eq!(started_roots(&alone.top, &targets), roots);
}

#[test]
fn the_directories_above_the_tree_are_read_by_neither_cargo_nor_rustup() {
    let tree = Tree::placed(MANIFEST, "parent/tree");
    let parent = tree.scratch.join("parent");
    write(&parent.join(".cargo/config.toml"), "this is no table [\n");
    write(
        &parent.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"absent-9.9.9\"\n",
    );
    write(
        &parent.join("Cargo.toml"),
        "[workspace]\nmembers = [\"members/*\"]\n",
    );
    assert_eq!(
        tree.entry(),
        decided(ROOT),
        "started beside the tree's parent"
    );

    let mut inside = tree.tool(host_path(), CRATE);
    let (code, out, err) = finished(inside.current_dir(&parent));
    assert_eq!(
        (code, out.as_str()),
        (Some(1), ""),
        "started in the tree's parent: {err}"
    );
    let reason = "plant-runner roots: cargo metadata exited ";
    assert!(err.starts_with(reason) && err.lines().count() == 1, "{err}");
}

#[test]
fn a_configuration_file_of_either_name_at_the_tree_s_top_is_cargo_s_home_configuration() {
    for name in ["config.toml", "config"] {
        let tree = Tree::new(MANIFEST);
        write(&tree.path(name), "this is no table [\n");
        let (code, out, err) = tree.asked_with(host_path());
        assert_eq!((code, out.as_str()), (Some(1), ""), "{name}: {err}");
        let reason = "plant-runner roots: cargo metadata exited 101";
        assert!(
            err.starts_with(reason) && err.lines().count() == 1,
            "{name}: {err}"
        );
        write(&tree.path(name), "[alias]\nlisted = \"metadata\"\n");
        let (code, out, _) = tree.asked_with(host_path());
        assert_eq!(code, Some(0), "{name}: a configuration Cargo reads");
        assert!(out.starts_with("{\"failover_unit\": ["), "{name}: {out}");
    }
}

#[test]
fn the_named_cargo_answers_and_a_cargo_of_the_path_is_left_unstarted() {
    let tree = Tree::new(MANIFEST);
    let standins = tree.scratch.join("standins");
    fs::create_dir(&standins).expect("the stand-ins' directory is made");
    let other = "#!/bin/sh\nprintf '{\"packages\": [{\"manifest_path\": \"%s\", \"targets\": \
                 [{\"kind\": [\"test\"], \"name\": \"failover_unit\", \"src_path\": \
                 \"%s/src/net_unit.rs\"}]}], \"workspace_root\": \"%s\"}' \"$7\" \"$(dirname \"$7\")\" \
                 \"$(dirname \"$7\")\"\n";
    executable(&standins.join("cargo"), other);
    let mut path = standins.clone().into_os_string();
    path.push(":");
    path.push(host_path());
    let (code, out, err) = tree.asked_with(path.clone());
    assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
    assert!(
        out.contains("\"failover_unit\": [\"crates/kestrike/src/failover_unit.rs\", true]"),
        "{out}"
    );

    let stand_in = standins.join("cargo");
    let (code, out, err) = finished(&mut tree.tool_of(stand_in.as_os_str(), path, CRATE));
    let line = "{\"failover_unit\": [\"crates/kestrike/src/net_unit.rs\", true]}\n";
    assert_eq!((code, out.as_str(), err.as_str()), (Some(0), line, ""));
}

#[test]
fn a_workspace_root_that_cargo_names_outside_the_tree_is_no_answer() {
    let outside = |err: &str| {
        err.starts_with("plant-runner roots: cargo's answer names the workspace root ")
            && err.ends_with(" outside the tree\n")
            && err.lines().count() == 1
    };
    let line = "{\"failover_unit\": [\"src/failover_unit.rs\", true], \"net_unit\": \
                [\"src/net_unit.rs\", true]}\n";

    let top = Tree::new(MANIFEST);
    let krate = top.path(CRATE);
    write(
        &krate.join("Cargo.toml"),
        format!("{MANIFEST}\n[workspace]\n"),
    );
    let (code, out, err) = finished(&mut top.tool_on(&krate, "."));
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (Some(0), line, ""),
        "a crate at the tree's top that is its own workspace"
    );
    write(&krate.join("Cargo.toml"), MANIFEST);
    write(
        &top.path("crates/Cargo.toml"),
        "[workspace]\nmembers = [\"kestrike\"]\nresolver = \"3\"\n",
    );
    let (code, out, err) = finished(&mut top.tool_on(&krate, "."));
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    assert!(
        outside(&err),
        "a crate at the tree's top under a workspace above it: {err}"
    );
    write(&top.path("crates/Cargo.toml"), "this is no table [\n");
    let (code, out, err) = finished(&mut top.tool_on(&krate, "."));
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    let reason = "plant-runner roots: cargo metadata exited 101: ";
    assert!(
        err.starts_with(reason) && err.lines().count() == 1,
        "a crate at the tree's top under a file that is no manifest: {err}"
    );

    let pointing = swapped(
        "edition = \"2024\"\n",
        "edition = \"2024\"\nworkspace = \"../../..\"\n",
    );
    let tree = Tree::new(&pointing);
    write(
        &tree.scratch.join("Cargo.toml"),
        "[workspace]\nmembers = [\"tree/crates/kestrike\"]\nresolver = \"3\"\n",
    );
    let (code, out, err) = tree.asked_with(host_path());
    assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
    assert!(
        outside(&err),
        "a manifest that names a workspace above the tree: {err}"
    );
    let inside = swapped(
        "edition = \"2024\"\n",
        "edition = \"2024\"\nworkspace = \"../..\"\n",
    );
    let tree = Tree::new(&inside);
    write(
        &tree.path("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/kestrike\"]\nresolver = \"3\"\n",
    );
    assert_eq!(
        tree.entry(),
        decided(ROOT),
        "a manifest that names the workspace at the tree's top"
    );
}

#[test]
fn the_first_end_of_options_is_no_argument_wherever_it_stands() {
    let tree = Tree::new(MANIFEST);
    let line = "{\"failover_unit\": [\"crates/kestrike/src/failover_unit.rs\", true], \"net_unit\": \
                [\"crates/kestrike/src/net_unit.rs\", true]}\n";
    let mut named = OsString::from("--cargo=");
    named.push(pinned_cargo());
    let run = |words: &[&OsStr]| {
        let mut command = Command::new(BINARY);
        command
            .arg(&tree.top)
            .args(["plant-runner", "roots"])
            .args(words)
            .current_dir(&tree.scratch)
            .env_clear()
            .env("PATH", host_path())
            .envs(toolchain());
        finished(&mut command)
    };
    let (top, marker, krate) = (tree.top.as_os_str(), OsStr::new("--"), OsStr::new(CRATE));
    let (code, out, err) = run(&[top, &named, marker, krate]);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (Some(0), line, ""),
        "the option between the tree and the marker"
    );
    write(&tree.path("--/Cargo.toml"), MANIFEST);
    let (code, out, err) = run(&[top, &named, marker]);
    let refused = "usage: plant-runner roots [-h] --cargo PATH TREE CRATE\nplant-runner roots: error: \
                   the following arguments are required: CRATE\n";
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (Some(2), "", refused),
        "a marker behind the option names no crate"
    );
}

#[test]
fn the_answer_is_one_line_and_a_standard_output_that_refuses_it_exits_120() {
    let tree = Tree::new(MANIFEST);
    let (code, out, err) = tree.asked_with(host_path());
    let line = "{\"failover_unit\": [\"crates/kestrike/src/failover_unit.rs\", true], \"net_unit\": \
                [\"crates/kestrike/src/net_unit.rs\", true]}\n";
    assert_eq!((code, out.as_str(), err.as_str()), (Some(0), line, ""));

    for spelled in ["./crates//kestrike/.", "crates/./kestrike"] {
        let (code, out, err) = finished(&mut tree.tool(host_path(), spelled));
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (Some(0), line, ""),
            "{spelled}"
        );
    }

    let full = || {
        fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("/dev/full opens")
    };
    let mut answer = tree.tool(host_path(), CRATE);
    let (code, _, err) = finished(answer.stdout(full()));
    assert_eq!((code, err.as_str()), (Some(120), ""), "the answer's line");
    let mut help = tree.tool(host_path(), CRATE);
    let (code, _, err) = finished(help.arg("--help").stdout(full()));
    assert_eq!((code, err.as_str()), (Some(120), ""), "the help");
}

#[test]
fn a_manifest_that_is_a_link_out_of_the_tree_is_refused_ahead_of_cargo() {
    let tree = Tree::new(MANIFEST);
    let outer = tree.scratch.join("outer/Cargo.toml");
    write(&outer, MANIFEST);
    fs::remove_file(tree.path("crates/kestrike/Cargo.toml")).expect("the manifest goes");
    symlink(&outer, tree.path("crates/kestrike/Cargo.toml")).expect("the link is made");
    let (code, out, err) = tree.asked_with(host_path());
    let reason = "plant-runner roots: the crate's manifest crates/kestrike/Cargo.toml leaves the \
                  checkout through a link\n";
    assert_eq!((code, out.as_str(), err.as_str()), (Some(2), "", reason));

    let inner = Tree::new(MANIFEST);
    write(&inner.path("kept/Cargo.toml"), MANIFEST);
    fs::remove_file(inner.path("crates/kestrike/Cargo.toml")).expect("the manifest goes");
    symlink(
        "../../kept/Cargo.toml",
        inner.path("crates/kestrike/Cargo.toml"),
    )
    .expect("the link is made");
    let (code, _, err) = inner.asked_with(host_path());
    assert_eq!(
        (code, err.as_str()),
        (Some(0), ""),
        "a link to a manifest of the tree"
    );
}
