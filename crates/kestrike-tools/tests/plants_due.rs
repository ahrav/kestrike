//! These tests start `bash scripts/rust-lane.sh plants-due` in a Git checkout of their own, which
//! holds the lane script and the files its rule loads from this tree, a crate `kestrike` whose
//! library root and test target's root each include a file that declares the module `a`, and a store
//! of two plants: one whose record names that target and one whose record names none. The lane
//! starts the tool `plants-due`, which holds the rule. The checkout's `scripts/tool.sh` is a
//! stand-in that starts this build's tool, and the tool starts `cargo` for each tree the rule asks
//! about.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::plant_runner::repository::{claimed, executable, git_in, host_path, write};
use crate::plant_runner::roots::{pinned_cargo, toolchain};

const NOT_DUE: &str = "not due: base...HEAD changes no plant, no file a plant names, no file of the \
                       runner or its self-tests, and not Cargo.lock";
const WHOLE: &str = "run: bash scripts/rust-lane.sh plants";
const MANIFEST: &str = "[package]\nname = \"kestrike\"\n\n[[test]]\nname = \"net_unit\"\npath = \
                        \"src/net_unit.rs\"\n\n# The unit tests of one module.\n[[test]]\nname = \
                        \"failover_unit\"\npath = \"src/failover_unit.rs\"\n";
const ROOT: &str = "::core::include!(\"mod.rs\");\n";
const TARGET_PROOF: &str = "crates/kestrike/src/a/unit_tests.rs";
const LIBRARY_PROOF: &str = "crates/kestrike/src/a/serve_tests.rs";
const LIBRARY_ROOT: &str = "crates/kestrike/src/lib.rs";
const STORE: &str = "verification/plants";
const REFUSED: &str = "plant-runner roots: cargo metadata exited 101: ";

fn tool() -> &'static str {
    let tool = env!("CARGO_BIN_EXE_kestrike-tools");
    assert!(!tool.contains('\''), "{tool} stands in single quotes");
    tool
}

fn forwarded() -> String {
    format!(
        "case \"$1\" in plants-due | lane-read | lane-supervise) exec '{}' \"$(dirname \"$0\")/..\" \"$@\" ;; esac\n",
        tool()
    )
}

fn record(id: &str, proof: &str, target: Option<&str>) -> String {
    let target = target.map_or_else(String::new, |name| format!(r#", "target": "{name}""#));
    format!(
        r#"{{"id": "{id}", "files": ["crates/kestrike/src/a/{id}.rs"], "proof": "{proof}"{target}}}"#
    )
}

struct Checkout {
    scratch: PathBuf,
    root: PathBuf,
    env: Vec<(OsString, OsString)>,
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

impl Checkout {
    /// `new` commits the checkout on the branch `base`, with `manifest` as the crate's manifest and
    /// `target` as the test target the second plant's record names.
    fn new(manifest: &str, target: &str) -> Self {
        Self::holding(manifest, target, &[])
    }

    fn holding(manifest: &str, target: &str, files: &[(&str, &str)]) -> Self {
        Self::prepared(manifest, target, |checkout| {
            for (path, text) in files {
                write(&checkout.path(path), text);
            }
        })
    }

    /// `prepared` is [`Checkout::new`] with `setup` run on the checkout's files ahead of the commit
    /// of `base`.
    fn prepared(manifest: &str, target: &str, setup: impl FnOnce(&Self)) -> Self {
        let base = crate::scratch_support::scratch_root()
            .canonicalize()
            .expect("the scratch base resolves");
        let scratch = claimed(&base, "due");
        let root = scratch.join("checkout");
        let mut checkout = Self {
            scratch,
            root,
            env: Vec::new(),
        };
        let (scratch, root) = (checkout.scratch.clone(), checkout.root.clone());
        let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for name in ["rust-lane.sh", "test-inventory.json"] {
            let text = fs::read(tree.join("scripts").join(name)).expect("the tree's file reads");
            write(&root.join("scripts").join(name), text);
        }
        let launcher = format!(
            "#!/bin/sh\nexec '{}' \"$(dirname \"$0\")/..\" \"$@\"\n",
            tool()
        );
        write(&root.join("scripts/tool.sh"), launcher);
        let source = root.join("crates/kestrike/src");
        write(&root.join("crates/kestrike/Cargo.toml"), manifest);
        for (path, text) in [
            ("lib.rs", ROOT),
            ("failover_unit.rs", "::core::include!(\"unit.rs\");\n"),
            ("unit.rs", "mod a;\n"),
            ("net_unit.rs", ROOT),
            ("mod.rs", "mod a;\n"),
            ("a/mod.rs", "mod serve_tests;\nmod unit_tests;\n"),
            ("a/serve_tests.rs", "#[test]\nfn one() {}\n"),
            ("a/unit_tests.rs", "#[test]\nfn two() {}\n"),
        ] {
            write(&source.join(path), text);
        }
        let store = root.join(STORE);
        for (id, proof, target) in [
            ("p-library", "a::serve_tests::one", None),
            ("p-target", "a::unit_tests::two", Some(target)),
        ] {
            write(
                &store.join(id).join("plant.json"),
                record(id, proof, target),
            );
            write(&store.join(id).join("plant.patch"), "changed\n");
        }
        write(&scratch.join("gitconfig"), "");
        fs::create_dir(scratch.join("tmp")).expect("the child's temporary directory is made");
        let standins = scratch.join("standins");
        fs::create_dir(&standins).expect("the stand-ins' directory is made");
        let cargo = pinned_cargo();
        let cargo = cargo.to_str().expect("the Cargo's path is UTF-8");
        assert!(!cargo.contains('\''), "{cargo} stands in single quotes");
        let rustup = format!(
            "#!/bin/sh\n[ \"$*\" = 'which --toolchain pinned cargo' ] || exit 1\necho '{cargo}'\n"
        );
        executable(&standins.join("rustup"), &rustup);
        let mut path = standins.into_os_string();
        path.push(":");
        path.push(host_path());
        for (name, value) in [
            ("PATH", path),
            ("STABLE", OsString::from("pinned")),
            ("PYTHONDONTWRITEBYTECODE", OsString::from("1")),
            ("TMPDIR", scratch.join("tmp").into_os_string()),
            ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
            (
                "GIT_CONFIG_GLOBAL",
                scratch.join("gitconfig").into_os_string(),
            ),
            ("GIT_CEILING_DIRECTORIES", scratch.clone().into_os_string()),
            ("EVIDENCE", scratch.join("evidence").into_os_string()),
            (
                "GITHUB_STEP_SUMMARY",
                scratch.join("summary.md").into_os_string(),
            ),
            ("LC_ALL", OsString::from("C")),
            ("GIT_AUTHOR_NAME", OsString::from("fixture")),
            ("GIT_AUTHOR_EMAIL", OsString::from("fixture@invalid")),
            ("GIT_COMMITTER_NAME", OsString::from("fixture")),
            ("GIT_COMMITTER_EMAIL", OsString::from("fixture@invalid")),
        ] {
            checkout.env.push((OsString::from(name), value));
        }
        checkout.env.extend(toolchain());
        setup(&checkout);
        checkout.git(&["init", "--quiet", "--initial-branch=base"]);
        checkout.commit();
        checkout
    }

    fn git(&self, args: &[&str]) -> String {
        git_in(&self.root, &self.env, args)
    }

    fn commit(&self) {
        self.git(&["add", "--all"]);
        let commit = [
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            "a change",
        ];
        self.git(&commit);
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// `due` creates or resets branch `change` at `base`, commits the callback's edits, and returns
    /// the lines the rule prints for the change from `base` to that commit.
    fn due(&self, change: impl FnOnce(&Self)) -> Vec<String> {
        let (code, out, err) = self.ran(change);
        assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
        out.lines().map(str::to_owned).collect()
    }

    /// `unanswered` is [`Checkout::due`] for a run in which the tool reports that Cargo refused the
    /// manifest of `trees` trees: standard error holds that many lines, each the tool's.
    fn unanswered(&self, trees: usize, change: impl FnOnce(&Self)) -> Vec<String> {
        let (code, out, err) = self.ran(change);
        assert_eq!(code, Some(0), "{out}{err}");
        let refusals: Vec<&str> = err.lines().collect();
        assert_eq!(refusals.len(), trees, "{err}");
        assert!(
            refusals.iter().all(|line| line.starts_with(REFUSED)),
            "{err}"
        );
        out.lines().map(str::to_owned).collect()
    }

    /// `ran` does what [`Checkout::due`] does for a run of any exit, and returns the rule's exit
    /// code, standard output and standard error.
    fn ran(&self, change: impl FnOnce(&Self)) -> (Option<i32>, String, String) {
        self.git(&["checkout", "--quiet", "-B", "change", "base"]);
        change(self);
        self.commit();
        self.lane(&["base"])
    }

    /// `lane` starts the rule in the checkout with the bases `args` and returns its exit code,
    /// standard output and standard error.
    fn lane(&self, args: &[&str]) -> (Option<i32>, String, String) {
        let done = Command::new("bash")
            .args(["scripts/rust-lane.sh", "plants-due"])
            .args(args)
            .current_dir(&self.root)
            .env_clear()
            .envs(self.env.iter().cloned())
            .output()
            .expect("bash starts");
        (
            done.status.code(),
            String::from_utf8_lossy(&done.stdout).into_owned(),
            String::from_utf8_lossy(&done.stderr).into_owned(),
        )
    }
    fn append(&self, relative: &str, text: &str) {
        let mut held = fs::read_to_string(self.path(relative)).expect("the file reads");
        held.push_str(text);
        write(&self.path(relative), held);
    }

    fn replace(&self, relative: &str, from: &str, to: &str) {
        let held = fs::read_to_string(self.path(relative)).expect("the file reads");
        assert!(held.contains(from), "{relative} holds {from:?}");
        write(&self.path(relative), held.replace(from, to));
    }

    fn link(&self, relative: &str, target: &str) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().expect("a link has a parent")).expect("the parent stands");
        let _ = fs::remove_file(&path);
        std::os::unix::fs::symlink(target, path).expect("the link is made");
    }

    fn remove(&self, relative: &str) {
        let path = self.path(relative);
        if path.is_dir() && !path.is_symlink() {
            fs::remove_dir_all(path).expect("the directory goes");
        } else {
            fs::remove_file(path).expect("the file goes");
        }
    }
}

type Row = (&'static str, fn(&Checkout), Vec<String>);

fn due_plant(name: &str, what: &str) -> Vec<String> {
    named(&[(name, what)])
}

fn whole_store(paths: &[&str]) -> Vec<String> {
    let mut lines: Vec<String> = paths
        .iter()
        .map(|path| format!("due, the whole store: {path}"))
        .collect();
    lines.push(WHOLE.to_owned());
    lines
}

/// `no_root` returns the due line and the lane command for `p-target` when Cargo names no root file
/// for `target`, written as JSON text, in the merge base or in the checkout.
fn no_root(target: &str) -> Vec<String> {
    let reason = format!("Cargo names no root file for the test target {target}");
    due_plant("p-target", &reason)
}

fn not_due() -> Vec<String> {
    vec![NOT_DUE.to_owned()]
}

fn library(checkout: &Checkout) {
    checkout.append(LIBRARY_ROOT, ITEM);
}

fn note(checkout: &Checkout) {
    write(&checkout.path("docs/note.md"), "a note\n");
}

const MANIFEST_PATH: &str = "crates/kestrike/Cargo.toml";
const TARGET_ROOT: &str = "crates/kestrike/src/failover_unit.rs";
const DEFAULT_ROOT: &str = "crates/kestrike/tests/failover_unit.rs";
const MAIN_ROOT: &str = "crates/kestrike/tests/failover_unit/main.rs";
const ITEM: &str = "const _: () = ();\n";
const UNDECIDED: &str = "\"failover_unit\"";
const NAME: &str = "name = \"failover_unit\"";
const PATH: &str = "path = \"src/failover_unit.rs\"";
const TABLE: &str = "[[test]]\nname = \"failover_unit\"\npath = \"src/failover_unit.rs\"\n";
const DEFAULT_TEXT: &str = "#[path = \"../src/a/mod.rs\"]\nmod a;\n";
const MAIN_TEXT: &str = "#[path = \"../../src/a/mod.rs\"]\nmod a;\n";

fn swapped(from: &str, to: &str) -> String {
    assert!(MANIFEST.contains(from), "the manifest holds {from:?}");
    MANIFEST.replace(from, to)
}

#[test]
fn a_change_of_a_record_s_target_root_or_of_its_table_makes_its_plant_due() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let manifest = || due_plant("p-target", MANIFEST_PATH);
    let rows: [Row; 10] = [
        (
            "a file the root includes drops the proof's module",
            |checkout| write(&checkout.path("crates/kestrike/src/unit.rs"), ""),
            due_plant(
                "p-target",
                "the proof's file was crates/kestrike/src/a/unit_tests.rs and is none",
            ),
        ),
        (
            "the root drops the shared tree",
            |checkout| write(&checkout.path(TARGET_ROOT), ""),
            due_plant("p-target", TARGET_ROOT),
        ),
        (
            "another change of the root",
            |checkout| checkout.append(TARGET_ROOT, ITEM),
            due_plant("p-target", TARGET_ROOT),
        ),
        (
            "the table's path moves with the root",
            |checkout| {
                let moved = checkout.path("crates/kestrike/src/failover_cases.rs");
                fs::rename(checkout.path(TARGET_ROOT), moved).expect("the root moves");
                checkout.replace(
                    MANIFEST_PATH,
                    "src/failover_unit.rs",
                    "src/failover_cases.rs",
                );
            },
            due_plant(
                "p-target",
                "crates/kestrike/Cargo.toml, crates/kestrike/src/failover_cases.rs, \
                 crates/kestrike/src/failover_unit.rs",
            ),
        ),
        (
            "the table gains a key that Cargo's answer leaves out",
            |checkout| checkout.append(MANIFEST_PATH, "harness = false\n"),
            manifest(),
        ),
        (
            "the table gains a key with a value over lines",
            |checkout| {
                checkout.append(MANIFEST_PATH, "required-features = [\n    \"extra\",\n]\n");
            },
            manifest(),
        ),
        (
            "the table goes",
            |checkout| checkout.replace(MANIFEST_PATH, TABLE, ""),
            manifest(),
        ),
        (
            "another target's table",
            |checkout| {
                let moved = checkout.path("crates/kestrike/src/net_cases.rs");
                fs::rename(checkout.path("crates/kestrike/src/net_unit.rs"), moved)
                    .expect("the root moves");
                checkout.replace(MANIFEST_PATH, "src/net_unit.rs", "src/net_cases.rs");
            },
            manifest(),
        ),
        (
            "the manifest outside every table of a test target",
            |checkout| {
                checkout.replace(
                    MANIFEST_PATH,
                    "[package]\n",
                    "[package]\nedition = \"2024\"\n",
                )
            },
            manifest(),
        ),
        (
            "a comment above the target's table",
            |checkout| {
                checkout.replace(
                    MANIFEST_PATH,
                    "# The unit tests of one module.",
                    "# The cases.",
                )
            },
            manifest(),
        ),
    ];
    for (name, change, lines) in rows {
        assert_eq!(checkout.due(change), lines, "{name}");
    }
}

#[test]
fn a_change_that_touches_no_plant_with_a_target_reads_as_it_did() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let rows: [Row; 7] = [
        (
            "the helper scripts/reproduce-test.py",
            |checkout| write(&checkout.path("scripts/reproduce-test.py"), "# a helper\n"),
            not_due(),
        ),
        (
            "the selector scripts/select-tests.py",
            |checkout| write(&checkout.path("scripts/select-tests.py"), "# a selector\n"),
            not_due(),
        ),
        (
            "a file of the runner",
            |checkout| write(&checkout.path(RUN), "\n"),
            whole_store(&[RUN]),
        ),
        ("the library's root", library, not_due()),
        ("a file outside the crate", note, not_due()),
        (
            "the file of a proof whose record names no target",
            |checkout| checkout.append(LIBRARY_PROOF, ITEM),
            due_plant("p-library", LIBRARY_PROOF),
        ),
        (
            "the file of a proof whose record names a target",
            |checkout| checkout.append(TARGET_PROOF, ITEM),
            due_plant("p-target", TARGET_PROOF),
        ),
    ];
    for (name, change, lines) in rows {
        assert_eq!(checkout.due(change), lines, "{name}");
    }
}

#[test]
fn each_spelling_of_a_table_that_cargo_reads_gives_its_target_the_root_cargo_names() {
    let autotests = "[package]\nautotests = false\n";
    let shadowed = swapped("[package]\n", autotests)
        .replace(PATH, "\"pa\\u0074h\" = \"src/failover_unit.rs\"");
    let inline = "test = [{ name = \"net_unit\", path = \"src/net_unit.rs\" }, { name = \
                  \"failover_unit\", path = \"src/failover_unit.rs\" }]\n\n[package]\nname = \
                  \"kestrike\"\n";
    let string = swapped(
        "[[test]]\nname = \"net_unit\"",
        "[package.metadata]\nnote = \"\"\"\n[[test]]\nname = \"failover_unit\"\npath = \
         \"src/net_unit.rs\"\n\"\"\"\n\n[[test]]\nname = \"net_unit\"",
    );
    let indented = swapped(
        TABLE,
        "  [[test]]\n  name = \"failover_unit\"\n  path = \"src/failover_unit.rs\"\n",
    );
    let rows: [(&str, String); 13] = [
        (
            "a path with a dot step",
            swapped(PATH, "path = \"./src/failover_unit.rs\""),
        ),
        (
            "a path with a doubled slash",
            swapped(PATH, "path = \"src//failover_unit.rs\""),
        ),
        (
            "a path with an up step",
            swapped(PATH, "path = \"src/a/../failover_unit.rs\""),
        ),
        (
            "a path with an escape",
            swapped(PATH, "path = \"src/failover\\u005funit.rs\""),
        ),
        (
            "a path behind a quoted key",
            swapped(PATH, "\"path\" = \"src/failover_unit.rs\""),
        ),
        ("a path behind a quoted key with an escape", shadowed),
        (
            "a path written as a literal string",
            swapped(PATH, "path = 'src/failover_unit.rs'"),
        ),
        (
            "a name written as a literal string",
            swapped(NAME, "name = 'failover_unit'"),
        ),
        (
            "a name with a trailing comment",
            swapped(NAME, "name = \"failover_unit\" # the unit tests"),
        ),
        (
            "a name with no blanks around its sign",
            swapped(NAME, "name=\"failover_unit\""),
        ),
        ("a table behind an indented header", indented),
        ("an inline table", inline.to_owned()),
        (
            "a string over lines above the table that holds a table of the name",
            string,
        ),
    ];
    let shadow = [(DEFAULT_ROOT, "mod a {\n    mod unit_tests {}\n}\n")];
    for (name, manifest) in rows {
        let checkout = Checkout::holding(&manifest, "failover_unit", &shadow);
        assert_eq!(
            checkout.due(library),
            not_due(),
            "{name}: the library's root"
        );
        let root = checkout.due(|checkout| checkout.append(TARGET_ROOT, ITEM));
        assert_eq!(
            root,
            due_plant("p-target", TARGET_ROOT),
            "{name}: the target's root"
        );
        let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
        assert_eq!(
            proof,
            due_plant("p-target", TARGET_PROOF),
            "{name}: the proof's file"
        );
    }
}

#[test]
fn a_table_without_a_path_has_its_root_under_the_crate_s_tests() {
    let manifest = swapped(&format!("{PATH}\n"), "");
    let checkout = Checkout::new(&manifest, "failover_unit");
    let made = checkout.due(|checkout| write(&checkout.path(DEFAULT_ROOT), DEFAULT_TEXT));
    assert_eq!(
        made,
        due_plant("p-target", DEFAULT_ROOT),
        "a root that arrives"
    );

    let tableless = swapped(TABLE, "").replace("[package]\n", "[package]\nedition = \"2024\"\n");
    let noted = swapped(PATH, "# a note\u{2028}path = \"src/net_unit.rs\"");
    for (name, manifest, root, text) in [
        (
            "a file of the target's name",
            &manifest,
            DEFAULT_ROOT,
            DEFAULT_TEXT,
        ),
        (
            "a main.rs in a directory of the target's name",
            &manifest,
            MAIN_ROOT,
            MAIN_TEXT,
        ),
        (
            "a target that has no table",
            &tableless,
            DEFAULT_ROOT,
            DEFAULT_TEXT,
        ),
        (
            "a comment that holds a path behind a line separator",
            &noted,
            DEFAULT_ROOT,
            DEFAULT_TEXT,
        ),
    ] {
        let checkout = Checkout::holding(manifest, "failover_unit", &[(root, text)]);
        assert_eq!(
            checkout.due(library),
            not_due(),
            "{name}: the library's root"
        );
        let edited = checkout.due(|checkout| checkout.append(root, ITEM));
        assert_eq!(
            edited,
            due_plant("p-target", root),
            "{name}: the target's root"
        );
        let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
        assert_eq!(
            proof,
            due_plant("p-target", TARGET_PROOF),
            "{name}: the proof's file"
        );
    }

    let checkout = Checkout::holding(&manifest, "failover_unit", &[(DEFAULT_ROOT, DEFAULT_TEXT)]);
    let moved = checkout.due(|checkout| {
        checkout.remove(DEFAULT_ROOT);
        write(&checkout.path(MAIN_ROOT), MAIN_TEXT);
    });
    let both = format!("{DEFAULT_ROOT}, {MAIN_ROOT}");
    assert_eq!(
        moved,
        due_plant("p-target", &both),
        "a root that moves to the other default"
    );
    let second = checkout.due(|checkout| write(&checkout.path(MAIN_ROOT), MAIN_TEXT));
    assert_eq!(second, no_root(UNDECIDED), "a second default root arrives");
}

/// One state in which Cargo names no root file for the target: the case label, the manifest, the
/// files the merge base holds beside the fixture's, the target the record names, and the counts of
/// trees whose manifest Cargo refuses on a change under the crate and on a change outside it.
type Undecided = (
    &'static str,
    String,
    fn(&Checkout),
    &'static str,
    (usize, usize),
);

#[test]
fn a_target_cargo_names_no_root_file_for_is_due_for_every_change_of_the_crate() {
    let pathless = swapped(&format!("{PATH}\n"), "");
    let nested = format!("path = {}", "[".repeat(100_000));
    let long = format!("path = \"src/{}.rs\"", "a".repeat(300));
    let inherited = swapped("[package]\n", "[package]\nedition.workspace = true\n");
    let rows: [Undecided; 20] = [
        (
            "a target the manifest does not hold",
            MANIFEST.to_owned(),
            |_| (),
            "absent_unit",
            (0, 0),
        ),
        (
            "two paths in one table",
            format!("{MANIFEST}path = \"src/net_unit.rs\"\n"),
            |_| (),
            "failover_unit",
            (2, 1),
        ),
        (
            "a path that is a number",
            swapped(PATH, "path = 0"),
            |checkout| write(&checkout.path("crates/kestrike/0"), "mod a;\n"),
            "failover_unit",
            (2, 1),
        ),
        (
            "a path nested past the reader's depth",
            swapped(PATH, &nested),
            |_| (),
            "failover_unit",
            (2, 1),
        ),
        (
            "a bare carriage return in a comment of the table",
            swapped(PATH, "# a note\rpath = \"src/net_unit.rs\""),
            |_| (),
            "failover_unit",
            (2, 1),
        ),
        (
            "a header left open elsewhere in the manifest",
            format!("{MANIFEST}\n[[bench\n"),
            |_| (),
            "failover_unit",
            (2, 1),
        ),
        (
            "two tables of one name",
            format!("{MANIFEST}\n{TABLE}"),
            |_| (),
            "failover_unit",
            (2, 1),
        ),
        (
            "a path that names a directory",
            swapped("src/failover_unit.rs", "src/a"),
            |_| (),
            "failover_unit",
            (0, 0),
        ),
        (
            "a path that names no file",
            swapped("src/failover_unit.rs", "src/absent_unit.rs"),
            |_| (),
            "failover_unit",
            (0, 0),
        ),
        (
            "a path whose name passes the file name limit",
            swapped(PATH, &long),
            |_| (),
            "failover_unit",
            (0, 0),
        ),
        (
            "no path and no default root",
            pathless.clone(),
            |_| (),
            "failover_unit",
            (0, 0),
        ),
        (
            "no table, in a manifest of the 2015 edition that names another test target",
            swapped(TABLE, ""),
            |checkout| write(&checkout.path(DEFAULT_ROOT), DEFAULT_TEXT),
            "failover_unit",
            (0, 0),
        ),
        (
            "no path and two default roots",
            pathless.clone(),
            |checkout| {
                write(&checkout.path(DEFAULT_ROOT), DEFAULT_TEXT);
                write(&checkout.path(MAIN_ROOT), MAIN_TEXT);
            },
            "failover_unit",
            (0, 0),
        ),
        (
            "two default roots of which one is a link",
            pathless.clone(),
            |checkout| {
                write(&checkout.path(DEFAULT_ROOT), DEFAULT_TEXT);
                checkout.link(MAIN_ROOT, "../../src/failover_unit.rs");
            },
            "failover_unit",
            (0, 0),
        ),
        (
            "a default root beside a directory named main.rs",
            pathless,
            |checkout| {
                write(&checkout.path(DEFAULT_ROOT), DEFAULT_TEXT);
                write(&checkout.path(MAIN_ROOT).join("kept"), "");
            },
            "failover_unit",
            (0, 0),
        ),
        (
            "a root that is a link inside the crate",
            MANIFEST.to_owned(),
            |checkout| checkout.link(TARGET_ROOT, "unit.rs"),
            "failover_unit",
            (0, 0),
        ),
        (
            "a root behind a directory that is a link",
            swapped("src/failover_unit.rs", "src/linked/failover_unit.rs"),
            |checkout| {
                write(
                    &checkout.path("crates/kestrike/src/units/failover_unit.rs"),
                    "#[path = \"../a/mod.rs\"]\nmod a;\n",
                );
                checkout.link("crates/kestrike/src/linked", "units");
            },
            "failover_unit",
            (0, 0),
        ),
        (
            "a regular root outside the crate, which the merge base's tree leaves out",
            swapped("src/failover_unit.rs", "../shared/root.rs"),
            |checkout| {
                write(
                    &checkout.path("crates/shared/root.rs"),
                    "#[path = \"../kestrike/src/a/mod.rs\"]\nmod a;\n",
                );
            },
            "failover_unit",
            (0, 0),
        ),
        (
            "a key the manifest takes from the workspace, which the merge base's tree leaves out",
            inherited,
            |checkout| {
                let root = "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n\n[workspace.package]\nedition = \"2024\"\n";
                write(&checkout.path("Cargo.toml"), root);
            },
            "failover_unit",
            (1, 0),
        ),
        (
            "a manifest of another member of the checkout's workspace that Cargo refuses",
            MANIFEST.to_owned(),
            |checkout| {
                let root = "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n";
                write(&checkout.path("Cargo.toml"), root);
                write(&checkout.path("crates/broken/Cargo.toml"), "[package\n");
            },
            "failover_unit",
            (1, 1),
        ),
    ];
    for (name, manifest, files, target, (under, outside)) in rows {
        let checkout = Checkout::prepared(&manifest, target, files);
        let reason = no_root(&format!("\"{target}\""));
        let (crate_change, other_change) = if outside == 1 {
            (
                due_plant("p-target", LIBRARY_ROOT),
                due_plant("p-target", "docs/note.md"),
            )
        } else {
            (reason, not_due())
        };
        let elsewhere = checkout.unanswered(under, library);
        assert_eq!(
            elsewhere, crate_change,
            "{name}: a change of the library's root"
        );
        let elsewhere = checkout.unanswered(outside, note);
        assert_eq!(
            elsewhere, other_change,
            "{name}: a change outside the crate"
        );
        let proof = checkout.unanswered(under, |checkout| checkout.append(TARGET_PROOF, ITEM));
        assert_eq!(
            proof,
            due_plant("p-target", TARGET_PROOF),
            "{name}: the proof's file"
        );
    }
}

#[test]
fn a_root_outside_the_crate_is_compared_by_the_path_cargo_names_in_either_tree() {
    let outer = swapped("src/failover_unit.rs", "../shared/root.rs");
    let root = "crates/shared/root.rs";
    let text = "#[path = \"../kestrike/src/a/mod.rs\"]\nmod a;\n";
    let regular = Checkout::holding(&outer, "failover_unit", &[(root, text)]);
    let removed = regular.due(|checkout| checkout.remove(root));
    assert_eq!(
        removed,
        due_plant("p-target", root),
        "a regular root removed alone"
    );
    let edited = regular.due(|checkout| checkout.append(root, ITEM));
    assert_eq!(
        edited,
        due_plant("p-target", root),
        "a regular root changed"
    );

    let linked = Checkout::prepared(&outer, "failover_unit", |checkout| {
        write(&checkout.path("crates/shared/real.rs"), text);
        write(&checkout.path("crates/shared/other.rs"), text);
        checkout.link(root, "real.rs");
    });
    let pointed = linked.due(|checkout| checkout.link(root, "other.rs"));
    assert_eq!(
        pointed,
        due_plant("p-target", root),
        "a link pointed at another file"
    );
    let behind = linked.due(|checkout| checkout.append("crates/shared/real.rs", ITEM));
    assert_eq!(
        behind,
        not_due(),
        "the file behind a link outside the crate"
    );
    assert_eq!(
        linked.due(library),
        no_root(UNDECIDED),
        "a change under the crate"
    );
}

#[test]
fn a_target_whose_root_is_a_link_is_due_for_every_change_of_the_crate() {
    let linked = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        checkout.link(TARGET_ROOT, "unit.rs");
    });
    let behind = linked.due(|checkout| checkout.append("crates/kestrike/src/unit.rs", ITEM));
    assert_eq!(
        behind,
        no_root(UNDECIDED),
        "a change of the file the root's link leads to"
    );
    let outside = linked.due(|checkout| write(&checkout.path("notes.txt"), "a note\n"));
    assert_eq!(outside, [NOT_DUE], "a change outside the crate");
    let plain = linked.due(|checkout| {
        checkout.remove(TARGET_ROOT);
        write(&checkout.path(TARGET_ROOT), "mod a;\n");
    });
    assert_eq!(
        plain,
        due_plant("p-target", TARGET_ROOT),
        "a link in the merge base alone"
    );

    let files = [(TARGET_ROOT, "mod a;\n")];
    let plain = Checkout::holding(MANIFEST, "failover_unit", &files);
    let root = plain.due(|checkout| checkout.append(TARGET_ROOT, ITEM));
    assert_eq!(
        root,
        due_plant("p-target", TARGET_ROOT),
        "a change of a root that is a regular file"
    );
    let made = plain.due(|checkout| {
        write(&checkout.path("crates/kestrike/src/held.rs"), "mod a;\n");
        checkout.link(TARGET_ROOT, "held.rs");
    });
    assert_eq!(
        made,
        due_plant("p-target", TARGET_ROOT),
        "a link in the checkout alone"
    );
}

#[test]
fn a_root_that_links_to_the_proof_s_file_of_the_library_s_walk_names_that_file() {
    let module = "#[test]\nfn proof() {}\n";
    let shared = format!("{module}\n#[path = \"support/a.rs\"]\nmod a;\n");
    let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        let source = checkout.path("crates/kestrike/src");
        fs::remove_dir_all(source.join("a")).expect("the module's directory goes");
        write(&source.join("lib.rs"), "mod a;\n");
        write(&source.join("a.rs"), &shared);
        write(&source.join("support/a.rs"), module);
        checkout.link(TARGET_ROOT, "a.rs");
        write(
            &checkout.path("verification/plants/p-target/plant.json"),
            record("p-target", "a::proof", Some("failover_unit")),
        );
    });
    let behind = checkout.due(|checkout| checkout.append("crates/kestrike/src/a.rs", ITEM));
    assert_eq!(
        behind,
        due_plant("p-target", "crates/kestrike/src/a.rs"),
        "a change of the file the root's link leads to"
    );
}

#[test]
fn a_target_whose_root_or_proof_resolves_in_neither_tree_is_due_for_every_change_of_the_crate() {
    let empty = [(TARGET_ROOT, "")];
    let checkout = Checkout::holding(MANIFEST, "failover_unit", &empty);
    let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
    let nowhere = due_plant("p-target", "the proof's file was none and is none");
    assert_eq!(
        proof, nowhere,
        "a root that declares no module of the proof"
    );
    assert_eq!(
        checkout.due(library),
        nowhere,
        "a change of the library's root"
    );
    assert_eq!(checkout.due(note), not_due(), "a change outside the crate");
}

#[test]
fn a_library_root_that_drops_the_tree_makes_the_plant_without_a_target_due_alone() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let dropped = checkout.due(|checkout| write(&checkout.path(LIBRARY_ROOT), ""));
    let gone = format!("the proof's file was {LIBRARY_PROOF} and is none");
    assert_eq!(dropped, due_plant("p-library", &gone));
}

#[test]
fn a_target_that_is_no_string_is_an_undecided_target() {
    let manifest = swapped(TABLE, "[[test]]\nname = \"7\"\n");
    let checkout = Checkout::prepared(&manifest, "failover_unit", |checkout| {
        write(
            &checkout.path("crates/kestrike/tests/7.rs"),
            "#[path = \"../src/b/mod.rs\"]\nmod a;\n",
        );
        write(
            &checkout.path("crates/kestrike/src/b/mod.rs"),
            "mod unit_tests;\n",
        );
        write(
            &checkout.path("crates/kestrike/src/b/unit_tests.rs"),
            "#[test]\nfn two() {}\n",
        );
        let record =
            record("p-target", "a::unit_tests::two", None).replace('}', r#", "target": 7}"#);
        write(
            &checkout.path("verification/plants/p-target/plant.json"),
            record,
        );
    });
    let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
    assert_eq!(
        proof,
        due_plant("p-target", TARGET_PROOF),
        "the proof's file"
    );
    assert_eq!(
        checkout.due(library),
        no_root("7"),
        "a change of the library's root"
    );
}

#[test]
fn a_record_nested_past_the_reader_s_depth_makes_the_whole_store_due() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let record = "verification/plants/p-target/plant.json";
    let edited = checkout.due(|checkout| write(&checkout.path(record), "[".repeat(100_000)));
    assert_eq!(edited, whole_store(&[record]));

    let nested = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        write(&checkout.path(record), "[".repeat(100_000));
    });
    let named = nested.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
    assert_eq!(
        named,
        not_due(),
        "the proof's file of a record that stays unread"
    );
    let patch = "verification/plants/p-target/plant.patch";
    let beside = nested.due(|checkout| checkout.append(patch, "more\n"));
    assert_eq!(
        beside,
        whole_store(&[patch]),
        "a file beside a record that stays unread"
    );
}

#[test]
fn a_link_outside_the_sources_in_the_merge_base_ends_no_run() {
    let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        checkout.link("crates/kestrike/tests/elsewhere", "/proc/self/environ");
    });
    assert_eq!(
        checkout.due(library),
        [NOT_DUE],
        "a link outside the sources at the merge base"
    );
}

/// A proof's module path of 129 names through a module that declares itself descends past the
/// walk's bound of 128 modules and ends the run with the walk's fault on standard error. The
/// control arm keeps the same path where the second module stands undeclared, and the walk ends
/// there with a verdict.
#[test]
fn a_fault_of_the_walk_ends_the_run_with_the_lane_s_error_line_and_no_verdict() {
    let test = "#[test]\nfn more() {}\n";
    let deep = format!("{}::more", vec!["a"; 129].join("::"));
    let chained = |checkout: &Checkout| {
        checkout.append(
            "crates/kestrike/src/a/mod.rs",
            "#[path = \"mod.rs\"]\nmod a;\n",
        );
    };
    let faulted = |checkout: &Checkout, name: &str| {
        let (code, out, err) = checkout.ran(|checkout| {
            checkout.append(LIBRARY_PROOF, test);
            checkout.append(TARGET_PROOF, test);
        });
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(code, Some(1), "{name}: {out}");
        assert!(
            matches!(lines[..], [line] if line.starts_with("::error::rust-lane.sh failed at line ")),
            "{name}: {out}"
        );
        assert!(
            err.contains("RecursionError: a module path of 129 names holds more than 128"),
            "{name}: {err}"
        );
    };
    let library = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        chained(checkout);
        let path = checkout.path("verification/plants/p-library/plant.json");
        write(&path, record("p-library", &deep, None));
    });
    faulted(&library, "the library's walk");
    let alone = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        chained(checkout);
        checkout.remove("verification/plants/p-library");
        let path = checkout.path("verification/plants/p-target/plant.json");
        write(&path, record("p-target", &deep, Some("failover_unit")));
    });
    faulted(&alone, "the walk from a target's root");
    let undeclared = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        let path = checkout.path("verification/plants/p-library/plant.json");
        write(&path, record("p-library", &deep, None));
    });
    let (code, out, err) = undeclared.ran(|checkout| checkout.append(LIBRARY_PROOF, test));
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(!err.contains("RecursionError"), "{err}");
}

/// By its text the link `leaving` stays in the merge base's tree: `src/hop/../../outside` is
/// `crates/kestrike/outside`. In the extracted tree `hop` is the `crates` directory, so `leaving`
/// names `outside` beside the extraction's directory.
#[test]
fn a_link_out_of_the_merge_base_s_tree_through_another_link_ends_the_run_with_no_verdict() {
    let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        checkout.link("crates/kestrike/src/hop", "../..");
        checkout.link("crates/kestrike/src/leaving", "hop/../../outside");
    });
    let (code, out, err) = checkout.ran(library);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        matches!(lines[..], [line] if line.starts_with("::error::rust-lane.sh failed at line ")),
        "{out}"
    );
    let refusal = "plants-due: 'crates/kestrike/src/leaving' is a link to 'hop/../../outside', \
                   which resolves outside the extraction's directory\n";
    assert_eq!(err, refusal);
    let left = fs::read_dir(checkout.scratch.join("tmp")).expect("the directory lists");
    assert_eq!(left.count(), 0, "the extraction's directory is removed");
}

#[test]
fn a_launcher_that_fails_leaves_each_target_undecided_and_ends_no_run() {
    let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        let failing = format!(
            "#!/bin/sh\n{}echo 'tool.sh: no rustup on PATH' >&2\necho '{{\"failover_unit\": \
             [\"crates/kestrike/src/failover_unit.rs\", true]}}'\nexit 127\n",
            forwarded()
        );
        write(&checkout.path("scripts/tool.sh"), failing);
    });
    let said = |trees: usize| "tool.sh: no rustup on PATH\n".repeat(trees);
    let (code, out, err) = checkout.ran(library);
    let lines: Vec<String> = out.lines().map(str::to_owned).collect();
    let due = due_plant("p-target", LIBRARY_ROOT);
    assert_eq!((code, lines, err), (Some(0), due, said(2)));
    let (code, out, err) = checkout.ran(note);
    let lines: Vec<String> = out.lines().map(str::to_owned).collect();
    let due = due_plant("p-target", "docs/note.md");
    assert_eq!((code, lines, err), (Some(0), due, said(1)));
    let (code, out, err) = checkout.ran(|checkout| checkout.append(TARGET_ROOT, ITEM));
    let lines: Vec<String> = out.lines().map(str::to_owned).collect();
    let due = due_plant("p-target", TARGET_ROOT);
    assert_eq!((code, lines, err), (Some(0), due, said(2)));
}

#[test]
fn a_workspace_s_root_above_the_checkout_and_its_temporary_directory_changes_no_answer() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let above = "[workspace]\nmembers = [\"members/*\"]\n";
    write(&checkout.scratch.join("Cargo.toml"), above);
    assert_eq!(checkout.due(library), not_due(), "the library's root");
    let root = checkout.due(|checkout| checkout.append(TARGET_ROOT, ITEM));
    assert_eq!(
        root,
        due_plant("p-target", TARGET_ROOT),
        "the target's root"
    );
}

const SOURCE: &str = "crates/kestrike/src/a";

fn stored(id: &str, files: &[&str], proof: &str) -> String {
    let files: Vec<String> = files.iter().map(|file| format!("\"{file}\"")).collect();
    format!(
        r#"{{"id": "{id}", "files": [{}], "proof": "{proof}"}}"#,
        files.join(", ")
    )
}

/// `library_store` returns a checkout whose `r01-caught` proof lives in `serve_tests.rs`. The
/// `r02-missed` proof lives inline in `owner.rs`. Both built-in records name
/// `crates/a/src/serve.rs`. Each `(id, files, proof)` in `more` adds a plant. `setup` runs ahead of
/// the commit of `base`.
fn library_store(more: &[(&str, &[&str], &str)], setup: impl FnOnce(&Checkout)) -> Checkout {
    Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        for plant in ["p-library", "p-target"] {
            checkout.remove(&format!("{STORE}/{plant}"));
        }
        let held: [(&str, &[&str], &str); 2] = [
            (
                "r01-caught",
                &["crates/a/src/serve.rs"],
                "a::serve_tests::one",
            ),
            (
                "r02-missed",
                &["crates/a/src/serve.rs", "crates/a/src/owner.rs"],
                "a::owner::tests::two",
            ),
        ];
        for (id, files, proof) in held.iter().chain(more) {
            let plant = checkout.path(STORE).join(id);
            write(&plant.join("plant.json"), stored(id, files, proof));
            write(&plant.join("plant.patch"), "changed\n");
        }
        let source = checkout.path(SOURCE);
        write(&source.join("mod.rs"), "mod serve_tests;\nmod owner;\n");
        let inline = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn two() {}\n}\n";
        write(&source.join("owner.rs"), inline);
        setup(checkout);
    })
}

fn touched(checkout: &Checkout, paths: &[&str]) {
    for path in paths {
        let mut held = fs::read_to_string(checkout.path(path)).unwrap_or_default();
        held.push_str("changed\n");
        write(&checkout.path(path), held);
    }
}

fn named(plants: &[(&str, &str)]) -> Vec<String> {
    let mut lines: Vec<String> = plants
        .iter()
        .map(|(plant, paths)| format!("due, plant {plant}: {paths}"))
        .collect();
    let ids: Vec<&str> = plants.iter().map(|(plant, _)| *plant).collect();
    lines.push(format!(
        "run: bash scripts/rust-lane.sh plants {}",
        ids.join(" ")
    ));
    lines
}

const RUNNER: [&str; 4] = [
    "crates/kestrike-tools/src/plants/proof.rs",
    "crates/kestrike-tools/src/plants_tests.rs",
    "crates/kestrike-tools/src/tools/plant_runner/mod.rs",
    "crates/kestrike-tools/tests/plant_runner/proofs.rs",
];
const MISSED_PATCH: &str = "verification/plants/r02-missed/plant.patch";
const MISSED_RECORD: &str = "verification/plants/r02-missed/plant.json";
const SERVE: &str = "crates/a/src/serve.rs";
const OWNER: &str = "crates/a/src/owner.rs";
const RUN: &str = "crates/kestrike-tools/src/plants/run.rs";

#[test]
fn a_change_makes_the_whole_store_due_or_the_plants_it_reaches_or_none() {
    let checkout = library_store(&[], |_| ());
    let proof = format!("{SOURCE}/serve_tests.rs");
    let inline = format!("{SOURCE}/owner.rs");
    let both = format!("{SERVE}, verification/plants/r01-caught/note");
    let rows: [Row; 17] = [
        (
            "the runner and its cases",
            |checkout| touched(checkout, &RUNNER),
            whole_store(&RUNNER),
        ),
        (
            "the lock at the checkout's top",
            |checkout| touched(checkout, &["Cargo.lock"]),
            whole_store(&["Cargo.lock"]),
        ),
        (
            "a plant's own file",
            |checkout| touched(checkout, &[MISSED_PATCH]),
            named(&[("r02-missed", MISSED_PATCH)]),
        ),
        (
            "a file one plant names",
            |checkout| touched(checkout, &[OWNER]),
            named(&[("r02-missed", OWNER)]),
        ),
        (
            "a file two plants name, beside a plant's own",
            |checkout| touched(checkout, &[SERVE, "verification/plants/r01-caught/note"]),
            named(&[("r01-caught", &both), ("r02-missed", SERVE)]),
        ),
        (
            "a file of the store outside every plant",
            |checkout| touched(checkout, &["verification/plants/README.md"]),
            whole_store(&["verification/plants/README.md"]),
        ),
        (
            "the whole store beside a plant",
            |checkout| touched(checkout, &[RUN, OWNER]),
            vec![
                format!("due, the whole store: {RUN}"),
                format!("due, plant r02-missed: {OWNER}"),
                WHOLE.to_owned(),
            ],
        ),
        (
            "a file of the tools crate beside the runner's directories",
            |checkout| {
                let beside = [
                    "crates/kestrike-tools/src/plants.rs",
                    "crates/kestrike-tools/src/red_green/record.rs",
                    "crates/kestrike-tools/src/tools/plant_runner.rs",
                    "crates/kestrike-tools/src/text.rs",
                ];
                touched(checkout, &beside);
            },
            not_due(),
        ),
        (
            "a proof's own test file",
            |checkout| touched(checkout, &[&format!("{SOURCE}/serve_tests.rs")]),
            named(&[("r01-caught", &proof)]),
        ),
        (
            "a proof inline in its module's file",
            |checkout| touched(checkout, &[&format!("{SOURCE}/owner.rs")]),
            named(&[("r02-missed", &inline)]),
        ),
        (
            "the file that declares the modules of two proofs and holds neither",
            |checkout| touched(checkout, &[&format!("{SOURCE}/mod.rs")]),
            not_due(),
        ),
        (
            "a file beside a proof's module that is no file of its path",
            |checkout| touched(checkout, &[&format!("{SOURCE}/owner_tests.rs")]),
            not_due(),
        ),
        (
            "a plant's record that is no JSON",
            |checkout| touched(checkout, &[MISSED_RECORD]),
            whole_store(&[MISSED_RECORD]),
        ),
        (
            "a removed plant",
            |checkout| checkout.remove("verification/plants/r02-missed"),
            not_due(),
        ),
        (
            "a plant's record removed beside its patch",
            |checkout| checkout.remove(MISSED_RECORD),
            whole_store(&[MISSED_RECORD]),
        ),
        (
            "a plant's file moved out of the store",
            |checkout| {
                touched(checkout, &["docs/plant.patch"]);
                checkout.remove(MISSED_PATCH);
            },
            named(&[("r02-missed", MISSED_PATCH)]),
        ),
        (
            "a file no plant names, a lock below the top among them",
            |checkout| {
                let unnamed = [
                    "crates/a/src/other.rs",
                    "scripts/hit-gate.py",
                    "docs/notes/r01-caught/note.md",
                    "crates/a/Cargo.lock",
                ];
                touched(checkout, &unnamed);
            },
            not_due(),
        ),
    ];
    for (name, change, lines) in rows {
        assert_eq!(checkout.due(change), lines, "{name}");
    }
}

#[test]
fn a_changed_path_of_fewer_than_four_parts_under_the_store_makes_the_whole_store_due() {
    let replaced = library_store(&[], |_| ());
    let file = replaced.due(|checkout| {
        checkout.remove(STORE);
        write(&checkout.path(STORE), "no directory\n");
    });
    assert_eq!(file, whole_store(&[STORE]), "the store replaced by a file");

    let readme = "verification/plants/README.md";
    let held = library_store(&[], |checkout| write(&checkout.path(readme), "the store\n"));
    let removed = held.due(|checkout| checkout.remove(readme));
    assert_eq!(
        removed,
        whole_store(&[readme]),
        "a file removed from directly under the store"
    );

    let new = "verification/plants/r03-new";
    let noted = library_store(&[], |checkout| write(&checkout.path(new), "a note\n"));
    let made = noted.due(|checkout| {
        checkout.remove(new);
        let record = stored("r03-new", &[SERVE, OWNER], "a::owner::tests::two");
        write(&checkout.path(new).join("plant.json"), record);
        write(&checkout.path(new).join("plant.patch"), "changed\n");
    });
    let lines = vec![
        format!("due, the whole store: {new}"),
        format!("due, plant r03-new: {new}/plant.json, {new}/plant.patch"),
        WHOLE.to_owned(),
    ];
    assert_eq!(
        made, lines,
        "a file under the store that a plant's directory replaces"
    );
}

#[test]
fn the_change_is_read_from_the_merge_base_and_origin_main_is_the_default_base() {
    let checkout = library_store(&[], |_| ());
    checkout.git(&["checkout", "--quiet", "-b", "change"]);
    touched(&checkout, &[OWNER]);
    checkout.commit();
    checkout.git(&["checkout", "--quiet", "base"]);
    touched(&checkout, &[RUN]);
    checkout.commit();
    checkout.git(&["checkout", "--quiet", "change"]);
    let (code, out, err) = checkout.lane(&["base"]);
    let lines: Vec<String> = out.lines().map(str::to_owned).collect();
    let due = named(&[("r02-missed", OWNER)]);
    assert_eq!(
        (code, lines, err.as_str()),
        (Some(0), due, ""),
        "a base that moved on"
    );

    checkout.git(&["update-ref", "refs/remotes/origin/main", "change"]);
    let (code, out, err) = checkout.lane(&[]);
    let default = NOT_DUE.replace("base...HEAD", "origin/main...HEAD") + "\n";
    assert_eq!(
        (code, out, err.as_str()),
        (Some(0), default, ""),
        "no base named"
    );

    let (code, out, err) = checkout.lane(&["absent"]);
    let refused = "plants-due: absent names no commit\n";
    assert_eq!((code, out.as_str(), err.as_str()), (Some(2), "", refused));
}

#[test]
fn a_copy_below_another_repository_names_no_due_plant() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    fs::rename(checkout.path(".git"), checkout.scratch.join(".git")).expect("the repository moves");
    let done = Command::new(tool())
        .arg(&checkout.root)
        .args(["plants-due", "HEAD"])
        .arg(pinned_cargo())
        .current_dir(&checkout.root)
        .env_clear()
        .envs(checkout.env.iter().cloned())
        .env_remove("GIT_CEILING_DIRECTORIES")
        .output()
        .expect("the tool starts");
    let err = String::from_utf8_lossy(&done.stderr);
    assert_eq!((done.status.code(), &done.stdout[..]), (Some(1), &b""[..]));
    assert!(err.contains("Not a git repository"), "{err}");
}

#[test]
fn the_walk_follows_each_declaration_and_each_path_attribute_to_the_file_that_holds_a_proof() {
    let more: [(&str, &[&str], &str); 4] = [
        (
            "p-path",
            &["crates/a/src/p-path.rs"],
            "a::tenure::tests::two",
        ),
        (
            "p-up",
            &["crates/a/src/p-up.rs"],
            "a::rollout::tests::rules::three",
        ),
        (
            "p-twice",
            &["crates/a/src/p-twice.rs"],
            "a::checkpoint::tests::saturation::four",
        ),
        ("p-mod", &["crates/a/src/p-mod.rs"], "a::deep::tests::five"),
    ];
    let checkout = library_store(&more, |checkout| {
        let source = checkout.path(SOURCE);
        for (path, text) in [
            (
                "mod.rs",
                "mod serve_tests;\nmod owner;\nmod tenure;\nmod rollout;\nmod checkpoint;\nmod deep;\n",
            ),
            (
                "tenure.rs",
                "#[cfg(test)]\n#[path = \"tenure_tests.rs\"]\npub(crate) mod tests;\n",
            ),
            ("tenure_tests.rs", "#[test]\nfn two() {}\n"),
            (
                "rollout/mod.rs",
                "#[cfg(test)]\n#[path = \"../rollout_tests/mod.rs\"]\npub(crate) mod tests;\n",
            ),
            ("rollout_tests/mod.rs", "mod rules;\n"),
            ("rollout_tests/rules.rs", "#[test]\nfn three() {}\n"),
            (
                "checkpoint.rs",
                "#[path = \"checkpoint_tests.rs\"]\n#[cfg(test)]\nmod tests;\n",
            ),
            (
                "checkpoint_tests.rs",
                "#[path = \"saturation_tests.rs\"]\nmod saturation;\n",
            ),
            ("saturation_tests.rs", "#[test]\nfn four() {}\n"),
            (
                "deep/mod.rs",
                "#[cfg(test)]\nmod tests {\n    #[test]\n    fn five() {}\n}\n",
            ),
        ] {
            write(&source.join(path), text);
        }
    });
    for (path, plant) in [
        ("tenure.rs", None),
        ("tenure_tests.rs", Some("p-path")),
        ("rollout/mod.rs", None),
        ("rollout_tests/mod.rs", None),
        ("rollout_tests/rules.rs", Some("p-up")),
        ("checkpoint.rs", None),
        ("checkpoint_tests.rs", None),
        ("saturation_tests.rs", Some("p-twice")),
        ("deep/mod.rs", Some("p-mod")),
    ] {
        let file = format!("{SOURCE}/{path}");
        let lines = checkout.due(|checkout| checkout.append(&file, "// changed\n"));
        let expected = plant.map_or_else(not_due, |plant| named(&[(plant, &file)]));
        assert_eq!(lines, expected, "{path}");
    }
}

#[test]
fn a_proof_whose_file_goes_or_whose_declaration_moves_or_goes_makes_its_plant_due() {
    let checkout = library_store(&[], |_| ());
    let proof = format!("{SOURCE}/serve_tests.rs");
    let removed = named(&[("r01-caught", &proof)]);
    let with = checkout.due(|checkout| {
        write(&checkout.path(SOURCE).join("mod.rs"), "mod owner;\n");
        checkout.remove(&proof);
    });
    assert_eq!(
        with, removed,
        "the proof's file removed with its declaration"
    );
    let beside = checkout.due(|checkout| checkout.remove(&proof));
    assert_eq!(
        beside, removed,
        "the proof's file removed beside its declaration"
    );

    let cut = checkout.due(|checkout| write(&checkout.path(SOURCE).join("mod.rs"), "mod owner;\n"));
    let gone = format!("the proof's file was {proof} and is none");
    assert_eq!(
        cut,
        named(&[("r01-caught", &gone)]),
        "the declaration removed"
    );
    let pointed = checkout.due(|checkout| {
        let declarations = "#[path = \"owner.rs\"]\nmod serve_tests;\nmod owner;\n";
        write(&checkout.path(SOURCE).join("mod.rs"), declarations);
    });
    let other = format!("the proof's file was {proof} and is {SOURCE}/owner.rs");
    assert_eq!(
        pointed,
        named(&[("r01-caught", &other)]),
        "the declaration pointed at another file"
    );
}

#[test]
fn the_lane_command_quotes_each_plant_s_name_for_the_shell() {
    let odd = "r 13;touch x";
    let more: [(&str, &[&str], &str); 1] =
        [(odd, &["crates/a/src/odd.rs"], "a::owner::tests::two")];
    let checkout = library_store(&more, |_| ());
    let lines = checkout.due(|checkout| touched(checkout, &["crates/a/src/odd.rs", OWNER]));
    let expected = [
        format!("due, plant {odd}: crates/a/src/odd.rs"),
        format!("due, plant r02-missed: {OWNER}"),
        String::from("run: bash scripts/rust-lane.sh plants 'r 13;touch x' r02-missed"),
    ];
    assert_eq!(lines, expected);
}

#[test]
fn a_root_where_a_walk_starts_in_one_tree_alone_leaves_its_target_undecided() {
    let answering = |checkout_starts: bool, base_starts: bool| {
        Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
            let launcher = format!(
                "#!/bin/sh\n{}case \"$4\" in\n*/checkout) echo '{{\"failover_unit\": \
                 [\"{TARGET_ROOT}\", {checkout_starts}]}}' ;;\n*) echo '{{\"failover_unit\": \
                 [\"{TARGET_ROOT}\", {base_starts}]}}' ;;\nesac\n",
                forwarded()
            );
            write(&checkout.path("scripts/tool.sh"), launcher);
        })
    };
    assert_eq!(
        answering(true, true).due(library),
        not_due(),
        "a start in both trees"
    );
    assert_eq!(
        answering(false, true).due(library),
        no_root(UNDECIDED),
        "a start in the merge base alone"
    );
    assert_eq!(
        answering(true, false).due(library),
        no_root(UNDECIDED),
        "a start in the checkout alone"
    );
}

#[test]
fn a_target_that_is_a_list_or_holds_a_lone_surrogate_is_printed_as_json_text() {
    for (name, target, shown) in [
        ("a list", "[\"failover_unit\"]", "[\"failover_unit\"]"),
        ("a lone surrogate", "\"\\ud800\"", "\"\\ud800\""),
    ] {
        let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
            let record = record("p-target", "a::unit_tests::two", None)
                .replace('}', &format!(", \"target\": {target}}}"));
            write(
                &checkout.path("verification/plants/p-target/plant.json"),
                record,
            );
        });
        assert_eq!(
            checkout.due(library),
            no_root(shown),
            "{name}: a change of the library's root"
        );
        let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
        assert_eq!(
            proof,
            due_plant("p-target", TARGET_PROOF),
            "{name}: the proof's file"
        );
    }
}

#[test]
fn a_record_without_a_target_is_judged_with_no_manifest_and_no_launcher() {
    let checkout = library_store(&[], |checkout| {
        let refusing = format!("#!/bin/sh\n{}exit 127\n", forwarded());
        write(&checkout.path("scripts/tool.sh"), refusing);
        checkout.remove(MANIFEST_PATH);
    });
    let proof = format!("{SOURCE}/serve_tests.rs");
    let (code, out, _) = checkout.ran(|checkout| touched(checkout, &[&proof]));
    let lines: Vec<String> = out.lines().map(str::to_owned).collect();
    assert_eq!((code, lines), (Some(0), named(&[("r01-caught", &proof)])));
}

#[test]
fn a_run_with_no_pinned_toolchain_makes_each_plant_with_a_target_due_for_every_change() {
    let mut checkout = Checkout::new(MANIFEST, "failover_unit");
    checkout.env.retain(|(name, _)| name != "STABLE");
    let unnamed = |trees: usize| "plant-runner roots: the caller names no Cargo\n".repeat(trees);
    for (name, change, path, trees) in [
        (
            "the library's root",
            library as fn(&Checkout),
            LIBRARY_ROOT,
            2,
        ),
        (
            "a file outside the crate",
            note as fn(&Checkout),
            "docs/note.md",
            1,
        ),
    ] {
        let (code, out, err) = checkout.ran(change);
        let lines: Vec<String> = out.lines().map(str::to_owned).collect();
        let due = due_plant("p-target", path);
        assert_eq!((code, lines, err), (Some(0), due, unnamed(trees)), "{name}");
    }
}

#[test]
fn a_proof_module_outside_the_crate_and_a_root_with_a_carriage_return_name_their_plant() {
    let outer = swapped("src/failover_unit.rs", "../shared/root.rs");
    let checkout = Checkout::prepared(&outer, "failover_unit", |checkout| {
        write(&checkout.path("crates/shared/root.rs"), "mod b;\n");
        write(
            &checkout.path("crates/shared/b/mod.rs"),
            "mod unit_tests;\n",
        );
        write(
            &checkout.path("crates/shared/b/unit_tests.rs"),
            "#[test]\nfn two() {}\n",
        );
        write(
            &checkout.path("verification/plants/p-target/plant.json"),
            record("p-target", "b::unit_tests::two", Some("failover_unit")),
        );
    });
    let proof = "crates/shared/b/unit_tests.rs";
    let edited = checkout.due(|checkout| checkout.append(proof, ITEM));
    assert_eq!(
        edited,
        due_plant("p-target", proof),
        "a proof module outside the crate"
    );
    let beside = checkout.due(|checkout| write(&checkout.path("crates/shared/note.rs"), ""));
    assert_eq!(beside, not_due(), "an unrelated file beside that module");

    let returned = swapped("src/failover_unit.rs", "src/failover\\runit.rs");
    let root = "crates/kestrike/src/failover\runit.rs";
    let checkout = Checkout::holding(&returned, "failover_unit", &[(root, "mod a;\n")]);
    let edited = checkout.due(|checkout| checkout.append(root, ITEM));
    assert_eq!(
        edited,
        due_plant("p-target", root),
        "a root whose name holds a carriage return"
    );
    assert_eq!(
        checkout.due(library),
        not_due(),
        "the library's root beside it"
    );
}

/// A roots reply that reads as a truthy value other than an object ends the run with exit 1 and
/// the reply on standard error. The control arms answer with an empty list and an empty object,
/// each of which leaves the target with no root and exit 0.
#[test]
fn a_roots_reply_that_is_no_object_ends_the_run_where_it_is_truthy() {
    let answering = |reply: &str| {
        Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
            let launcher = format!("#!/bin/sh\n{}echo '{reply}'\n", forwarded());
            write(&checkout.path("scripts/tool.sh"), launcher);
        })
    };
    let (code, out, err) = answering("[1]").ran(note);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        err.contains("plants-due: plant-runner roots gave [1], no object of targets"),
        "{err}"
    );
    for reply in ["[]", "{}"] {
        let (code, out, err) = answering(reply).ran(note);
        assert_eq!(code, Some(0), "{reply}: {out}{err}");
    }
}

/// A roots reply of JSON `null` on exit 0 is no answer: each plant with a target is due for a
/// change that touches no library file, as it is where the launcher fails. The control arm answers
/// with an empty object, which leaves the target with no root and the change `not due`.
#[test]
fn a_roots_reply_of_null_leaves_each_target_undecided() {
    let answering = |reply: &str| {
        Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
            let launcher = format!("#!/bin/sh\n{}echo '{reply}'\n", forwarded());
            write(&checkout.path("scripts/tool.sh"), launcher);
        })
    };
    assert_eq!(
        answering("null").due(note),
        due_plant("p-target", "docs/note.md")
    );
    assert_eq!(answering("{}").due(note), not_due());
}

/// A changed path whose name is no UTF-8 gives the verdict `not due` where it reaches no plant,
/// and ends the run with exit 1 under the store, where its line would be printed.
#[test]
fn a_changed_path_that_is_no_utf_8_ends_the_run_only_where_it_is_printed() {
    use std::os::unix::ffi::OsStrExt;
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let named = |relative: &[u8]| checkout.root.join(std::ffi::OsStr::from_bytes(relative));
    let (code, out, err) = checkout.ran(|_| write(&named(b"docs/\xff.md"), "x\n"));
    assert_eq!(
        (code, out.lines().collect::<Vec<_>>()),
        (Some(0), vec![NOT_DUE]),
        "{err}"
    );
    let (code, out, err) = checkout.ran(|_| write(&named(b"verification/plants/\xff"), "x\n"));
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        err.contains("plants-due: the changed path 'verification/plants/\\udcff' is no UTF-8"),
        "{err}"
    );
}

/// A store whose listing fails with `EACCES` holds no plant, so a change of a file a plant names
/// gives `not due`; the control arm lists the store and makes its plant due.
#[test]
fn a_store_whose_listing_is_refused_holds_no_plant() {
    use std::os::unix::fs::PermissionsExt;
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let store = checkout.path(STORE);
    let file = "crates/kestrike/src/a/p-library.rs";
    let mode = |bits: u32| fs::set_permissions(&store, fs::Permissions::from_mode(bits)).unwrap();
    let readable = checkout.due(|checkout| write(&checkout.path(file), ITEM));
    assert_eq!(readable, due_plant("p-library", file));
    mode(0o300);
    let denied = fs::read_dir(&store).is_err();
    let (code, out, err) = checkout.lane(&["base"]);
    mode(0o755);
    if denied {
        assert_eq!(
            (code, out.lines().collect::<Vec<_>>()),
            (Some(0), vec![NOT_DUE]),
            "{err}"
        );
    }
}

/// A target's row of a roots reply is a nonempty relative root as text with a JSON boolean. Each
/// other row ends the run with exit 1 and the row on standard error: a walk that fell back to the
/// library's roots in both trees would read this change of the target's root as `not due`. The
/// control arm answers with the target's own row, which makes the plant due for its root.
#[test]
fn a_target_s_row_that_is_no_relative_root_with_a_boolean_ends_the_run() {
    let answering = |row: &str| {
        Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
            let launcher = format!(
                "#!/bin/sh\n{}printf '%s\\n' '{{\"failover_unit\": {row}}}'\n",
                forwarded()
            );
            write(&checkout.path("scripts/tool.sh"), launcher);
        })
    };
    let root = |checkout: &Checkout| checkout.append(TARGET_ROOT, ITEM);
    let truthy = format!("[\"{TARGET_ROOT}\", 1]");
    let spelled =
        |from: &str, to: &str| format!("[\"{}\", true]", TARGET_ROOT.replacen(from, to, 1));
    let (dotted, doubled) = (spelled("/", "/./"), spelled("/", "//"));
    let (parent, slashed) = (
        spelled("/", "/../crates/"),
        format!("[\"{TARGET_ROOT}/\", true]"),
    );
    let rows = [
        ("a root that is a number", "[7, true]"),
        ("a start flag that is a number", truthy.as_str()),
        (
            "a start flag that is null",
            "[\"src/failover_unit.rs\", null]",
        ),
        ("an empty root", "[\"\", true]"),
        ("a root with a `.` part", dotted.as_str()),
        ("a root with an empty part", doubled.as_str()),
        ("a root with a `..` part", parent.as_str()),
        ("a root that ends in a slash", slashed.as_str()),
        ("an absolute root", "[\"/failover_unit.rs\", true]"),
        ("a root that names no path", "[\"\\ud800\", true]"),
        ("a root that is null", "[null, false]"),
        ("a row of three", "[\"src/failover_unit.rs\", true, true]"),
    ];
    for (name, row) in rows {
        let (code, out, err) = answering(row).ran(root);
        assert_eq!(code, Some(1), "{name}: {out}{err}");
        let refusal = format!("plants-due: plant-runner roots gave {row} for a target\n");
        assert!(err.contains(&refusal), "{name}: {err}");
    }
    let held = format!("[\"{TARGET_ROOT}\", true]");
    assert_eq!(
        answering(&held).due(root),
        due_plant("p-target", TARGET_ROOT),
        "the target's own row"
    );
}

/// Each refused arm's path differs from a name the store holds in bytes outside UTF-8 alone, and
/// the name is the path's text with U+FFFD in the place of each such byte. A path added under
/// `docs/` then reaches no file a plant lists, and a path removed under the store reaches no
/// plant's directory, so each run prints `not due`. Each control arm changes the name itself and
/// makes its plant due.
#[test]
fn a_changed_path_reaches_a_name_of_the_store_by_its_bytes_alone() {
    use std::os::unix::ffi::OsStrExt;
    let listed = "docs/\u{fffd}.md";
    let patch = "verification/plants/\u{fffd}/plant.patch";
    let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        let record = stored("p-library", &[listed], "a::serve_tests::one");
        write(&checkout.path(STORE).join("p-library/plant.json"), record);
        let record = stored("\u{fffd}", &["docs/held.md"], "a::serve_tests::one");
        write(&checkout.path(STORE).join("\u{fffd}/plant.json"), record);
        write(&checkout.path(patch), "changed\n");
        let beside = std::ffi::OsStr::from_bytes(b"verification/plants/\xff/held/note");
        write(&checkout.root.join(beside), "x\n");
    });
    let named = |relative: &[u8]| checkout.root.join(std::ffi::OsStr::from_bytes(relative));
    let (code, out, err) = checkout.ran(|_| write(&named(b"docs/\xff.md"), "x\n"));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!((code, lines), (Some(0), vec![NOT_DUE]), "a file: {err}");
    let (code, out, err) = checkout.ran(|_| {
        fs::remove_dir_all(named(b"verification/plants/\xff")).expect("the directory goes");
    });
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!((code, lines), (Some(0), vec![NOT_DUE]), "a plant: {err}");
    let file = checkout.due(|checkout| write(&checkout.path(listed), "x\n"));
    assert_eq!(file, due_plant("p-library", listed), "the listed file");
    let plant = checkout.due(|checkout| checkout.append(patch, "more\n"));
    let expected = [
        format!("due, plant \u{fffd}: {patch}"),
        String::from("run: bash scripts/rust-lane.sh plants '\u{fffd}'"),
    ];
    assert_eq!(plant, expected, "the plant's own file");
}

/// A file removed from a directory of the store whose name is one byte outside UTF-8 leaves the
/// directory standing, so the change reaches the store by the directory's bytes and the run ends
/// with exit 1, since the path's line cannot be printed. The control arm removes the whole
/// directory, which reaches no directory of the store and prints `not due`.
#[test]
fn a_file_removed_from_a_store_directory_outside_utf_8_ends_the_run() {
    use std::os::unix::ffi::OsStrExt;
    let named = |root: &Path, relative: &[u8]| root.join(std::ffi::OsStr::from_bytes(relative));
    let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        for file in [
            &b"verification/plants/\xff/held/note"[..],
            b"verification/plants/\xff/held/kept",
        ] {
            write(&named(&checkout.root, file), "x\n");
        }
    });
    let (code, out, err) = checkout.ran(|checkout| {
        fs::remove_file(named(&checkout.root, b"verification/plants/\xff/held/note"))
            .expect("the file goes");
    });
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        err.contains(
            "plants-due: the changed path 'verification/plants/\\udcff/held/note' is no UTF-8"
        ),
        "{err}"
    );
    let (code, out, err) = checkout.ran(|checkout| {
        fs::remove_dir_all(named(&checkout.root, b"verification/plants/\xff"))
            .expect("the directory goes");
    });
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!((code, lines), (Some(0), vec![NOT_DUE]), "{err}");
}

/// A directory of the store whose name is one byte outside UTF-8 holds a record, so it is a plant.
/// A change of the file its record lists makes it due, and the run ends with exit 1, since the
/// plant's line cannot be printed. A record whose proof holds a lone surrogate, in a module's
/// name or in the test's, is a plant as well, due for the file it lists. The control arm changes
/// a file no record lists and prints `not due`.
#[test]
fn a_store_directory_outside_utf_8_that_holds_a_record_is_a_plant() {
    use std::os::unix::ffi::OsStrExt;
    let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        let record = stored("p-bytes", &["docs/held.md"], "a::serve_tests::one");
        let plant = std::ffi::OsStr::from_bytes(b"verification/plants/\xff/plant.json");
        write(&checkout.root.join(plant), record);
        for (id, proof) in [
            ("p-module", "a::\\ud800::one"),
            ("p-test", "a::serve_tests::\\ud800"),
        ] {
            let listed = format!("docs/{id}.md");
            let record = stored(id, &[&listed], proof);
            write(&checkout.path(STORE).join(id).join("plant.json"), record);
            write(&checkout.path(&listed), "x\n");
        }
        write(&checkout.path("docs/held.md"), "x\n");
        write(&checkout.path("docs/free.md"), "x\n");
    });
    for id in ["p-module", "p-test"] {
        let listed = format!("docs/{id}.md");
        let due = checkout.due(|checkout| checkout.append(&listed, "more\n"));
        assert_eq!(due, due_plant(id, &listed), "{id}");
    }
    let (code, out, err) = checkout.ran(|checkout| checkout.append("docs/held.md", "more\n"));
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(
        err.contains("plants-due: the plant's name '\\udcff' is no UTF-8"),
        "{err}"
    );
    let (code, out, err) = checkout.ran(|checkout| checkout.append("docs/free.md", "more\n"));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!((code, lines), (Some(0), vec![NOT_DUE]), "{err}");
}

/// The library's proof is a link to a file whose name is one byte outside UTF-8, and the change
/// points the link at a second such file. Both names have one replaced text, so a comparison of
/// that text reads the proof as standing where it stood. The run compares the names' bytes and
/// ends with exit 1, since the line that names both files cannot be printed. The control arm
/// changes a file outside the crate.
#[test]
fn a_proof_that_moves_between_two_names_outside_utf_8_ends_the_run() {
    use std::os::unix::ffi::OsStrExt;
    let linked = |checkout: &Checkout, target: &[u8]| {
        let proof = checkout.path(LIBRARY_PROOF);
        fs::remove_file(&proof).expect("the proof's name is free");
        std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(target), proof)
            .expect("the link is made");
    };
    let checkout = Checkout::prepared(MANIFEST, "failover_unit", |checkout| {
        for name in [&b"a/\xfe.rs"[..], b"a/\xff.rs"] {
            let source = checkout.path("crates/kestrike/src");
            let file = source.join(std::ffi::OsStr::from_bytes(name));
            write(&file, "#[test]\nfn one() {}\n");
        }
        linked(checkout, b"\xfe.rs");
    });
    assert_eq!(checkout.due(note), not_due(), "a file outside the crate");
    let (code, out, err) = checkout.ran(|checkout| linked(checkout, b"\xff.rs"));
    assert_eq!(code, Some(1), "{out}{err}");
    let refusal = "plants-due: the reason \"the proof's file was crates/kestrike/src/a/\\udcfe.rs \
                   and is crates/kestrike/src/a/\\udcff.rs\" names a path that is no UTF-8 and \
                   stands in a line to print\n";
    assert!(err.contains(refusal), "{err}");
}

/// The checkout holds a graft file that makes the change's commit a parent of the base's, so a
/// Git that reads the file takes the change as the merge base, lists no changed path and the run
/// would print `not due`. The run reads each commit's stored parents and makes the plant of the
/// changed proof due, as the control arm does with no graft file. The lane script's own Git, which checks the base ahead of the tool, words its advice
/// on the file on standard error; the tool writes nothing there.
#[test]
fn a_graft_file_hides_no_changed_path_from_the_run() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let due = due_plant("p-library", LIBRARY_PROOF);
    let changed = checkout.due(|checkout| checkout.append(LIBRARY_PROOF, ITEM));
    assert_eq!(changed, due, "no graft file");
    let (base, change) = (
        checkout.git(&["rev-parse", "base"]),
        checkout.git(&["rev-parse", "change"]),
    );
    let graft = format!("{} {}\n", base.trim(), change.trim());
    write(&checkout.path(".git/info/grafts"), graft);
    let (code, out, err) = checkout.lane(&["base"]);
    let lines: Vec<String> = out.lines().map(str::to_owned).collect();
    assert_eq!((code, lines), (Some(0), due), "{err}");
    assert!(!err.contains("plants-due:"), "{err}");
}

/// The checkout holds a replacement ref that gives the change's tree the entries of the base's
/// tree, so a Git that follows the ref lists no changed path and the run would print `not due`.
/// The run reads each commit's own objects and makes the plant of the changed proof due, as the
/// control arm does with no replacement ref.
#[test]
fn a_replacement_ref_hides_no_changed_path_from_the_run() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let due = due_plant("p-library", LIBRARY_PROOF);
    let changed = checkout.due(|checkout| checkout.append(LIBRARY_PROOF, ITEM));
    assert_eq!(changed, due, "no replacement ref");
    checkout.git(&["replace", "change^{tree}", "base^{tree}"]);
    let (code, out, err) = checkout.lane(&["base"]);
    let lines: Vec<String> = out.lines().map(str::to_owned).collect();
    assert_eq!((code, lines, err.as_str()), (Some(0), due, ""));
}
