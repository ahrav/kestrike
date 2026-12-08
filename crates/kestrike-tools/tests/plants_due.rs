//! These tests start `bash scripts/rust-lane.sh plants-due` in a Git checkout of their own, which
//! holds the lane script and the files its rule loads from this tree, a crate `kestrike` whose
//! library root and test target's root each include a file that declares the module `a`, and a store
//! of two plants: one whose record names that target and one whose record names none. The rule is
//! Python text of the lane script, so each run starts `python3`.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::plant_runner::repository::{claimed, git_in, write};

const NOT_DUE: &str = "not due: base...HEAD changes no plant, no file a plant names, no file of the \
                       runner or its self-tests, and not Cargo.lock";
const MANIFEST: &str = "[package]\nname = \"kestrike\"\n\n[[test]]\nname = \"net_unit\"\npath = \
                        \"src/net_unit.rs\"\n\n# The unit tests of one module.\n[[test]]\nname = \
                        \"failover_unit\"\npath = \"src/failover_unit.rs\"\n";
const ROOT: &str = "::core::include!(\"mod.rs\");\n";
const TARGET_PROOF: &str = "crates/kestrike/src/a/unit_tests.rs";
const LIBRARY_PROOF: &str = "crates/kestrike/src/a/serve_tests.rs";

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
        for name in [
            "rust-lane.sh",
            "verify-receipts.py",
            "judge-rc11.py",
            "test-inventory.json",
        ] {
            let text = fs::read(tree.join("scripts").join(name)).expect("the tree's file reads");
            write(&root.join("scripts").join(name), text);
        }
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
        for (path, text) in files {
            write(&root.join(path), text);
        }
        let store = root.join("verification/plants");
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
        let path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
        for (name, value) in [
            ("PATH", path),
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

    /// `ran` does what [`Checkout::due`] does for a run of any exit, and returns the rule's exit
    /// code, standard output and standard error.
    fn ran(&self, change: impl FnOnce(&Self)) -> (Option<i32>, String, String) {
        self.git(&["checkout", "--quiet", "-B", "change", "base"]);
        change(self);
        self.commit();
        let done = Command::new("bash")
            .args(["scripts/rust-lane.sh", "plants-due", "base"])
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
}

type Row = (&'static str, fn(&Checkout), Vec<String>);

fn due_plant(name: &str, what: &str) -> Vec<String> {
    vec![
        format!("due, plant {name}: {what}"),
        format!("run: bash scripts/rust-lane.sh plants {name}"),
    ]
}

const MANIFEST_PATH: &str = "crates/kestrike/Cargo.toml";
const TARGET_ROOT: &str = "crates/kestrike/src/failover_unit.rs";
const ITEM: &str = "const _: () = ();\n";

#[test]
fn a_change_of_a_record_s_target_root_or_of_its_table_makes_its_plant_due() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let rows: [Row; 6] = [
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
                "crates/kestrike/src/failover_cases.rs, crates/kestrike/src/failover_unit.rs",
            ),
        ),
        (
            "the table gains a key",
            |checkout| checkout.append(MANIFEST_PATH, "harness = false\n"),
            due_plant(
                "p-target",
                "the manifest's table of the test target failover_unit changed",
            ),
        ),
        (
            "the table goes",
            |checkout| {
                let table = "[[test]]\nname = \"failover_unit\"\npath = \"src/failover_unit.rs\"\n";
                checkout.replace(MANIFEST_PATH, table, "");
            },
            due_plant(
                "p-target",
                "the manifest's table of the test target failover_unit cannot be read",
            ),
        ),
    ];
    for (name, change, lines) in rows {
        assert_eq!(checkout.due(change), lines, "{name}");
    }
}

#[test]
fn a_change_that_touches_no_plant_with_a_target_reads_as_it_did() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let rows: [Row; 9] = [
        (
            "the helper scripts/reproduce-test.py",
            |checkout| write(&checkout.path("scripts/reproduce-test.py"), "# a helper\n"),
            vec![NOT_DUE.to_owned()],
        ),
        (
            "the selector scripts/select-tests.py",
            |checkout| write(&checkout.path("scripts/select-tests.py"), "# a selector\n"),
            vec![NOT_DUE.to_owned()],
        ),
        (
            "a file of the runner",
            |checkout| {
                write(
                    &checkout.path("crates/kestrike-tools/src/plants/proof.rs"),
                    "\n",
                )
            },
            vec![
                "due, the whole store: crates/kestrike-tools/src/plants/proof.rs".to_owned(),
                "run: bash scripts/rust-lane.sh plants".to_owned(),
            ],
        ),
        (
            "another target's table",
            |checkout| {
                let moved = checkout.path("crates/kestrike/src/net_cases.rs");
                fs::rename(checkout.path("crates/kestrike/src/net_unit.rs"), moved)
                    .expect("the root moves");
                checkout.replace(MANIFEST_PATH, "src/net_unit.rs", "src/net_cases.rs");
            },
            vec![NOT_DUE.to_owned()],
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
            vec![NOT_DUE.to_owned()],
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
            vec![NOT_DUE.to_owned()],
        ),
        (
            "the library's root",
            |checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM),
            vec![NOT_DUE.to_owned()],
        ),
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
fn a_target_whose_table_the_rule_cannot_read_makes_its_plant_due_for_every_change_of_the_crate() {
    let unread = |target: &str| {
        due_plant(
            "p-target",
            &format!("the manifest's table of the test target {target} cannot be read"),
        )
    };
    let literal_name = MANIFEST.replace("name = \"failover_unit\"", "name = 'failover_unit'");
    let commented = MANIFEST.replace(
        "name = \"failover_unit\"",
        "name = \"failover_unit\" # the unit tests",
    );
    let literal_path = MANIFEST.replace(
        "path = \"src/failover_unit.rs\"",
        "path = 'src/failover_unit.rs'",
    );
    for changed in [&literal_name, &commented, &literal_path] {
        assert_ne!(changed, MANIFEST);
    }
    let by_file = due_plant("p-target", TARGET_PROOF);
    for (name, manifest, target) in [
        (
            "a target the manifest does not hold",
            MANIFEST,
            "absent_unit",
        ),
        (
            "a name written as a literal string",
            literal_name.as_str(),
            "failover_unit",
        ),
        (
            "a name with a trailing comment",
            commented.as_str(),
            "failover_unit",
        ),
        (
            "a path written as a literal string",
            literal_path.as_str(),
            "failover_unit",
        ),
    ] {
        let checkout = Checkout::new(manifest, target);
        let elsewhere =
            checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
        assert_eq!(
            elsewhere,
            unread(target),
            "{name}: a change of the library's root"
        );
        let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
        assert_eq!(proof, by_file, "{name}: the proof's file");
        let outside = checkout.due(|checkout| write(&checkout.path("docs/note.md"), "a note\n"));
        assert_eq!(outside, [NOT_DUE], "{name}: a change outside the crate");
    }
}

#[test]
fn a_table_without_a_path_has_its_root_under_the_crate_s_tests() {
    let manifest = MANIFEST.replace("path = \"src/failover_unit.rs\"\n", "");
    assert_ne!(manifest, MANIFEST);
    let checkout = Checkout::new(&manifest, "failover_unit");
    let root = "crates/kestrike/tests/failover_unit.rs";
    let made = checkout.due(|checkout| {
        write(
            &checkout.path(root),
            "#[path = \"../src/a/mod.rs\"]\nmod a;\n",
        );
    });
    assert_eq!(made, due_plant("p-target", root));
}

const TABLE: &str = "[[test]]\nname = \"failover_unit\"\npath = \"src/failover_unit.rs\"\n";

fn manifest_with(table: &str) -> String {
    assert!(MANIFEST.ends_with(TABLE));
    MANIFEST.replace(TABLE, table)
}

#[test]
fn a_table_is_compared_by_its_lines_and_ends_at_an_indented_header() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let changed = due_plant(
        "p-target",
        "the manifest's table of the test target failover_unit changed",
    );
    let gained = checkout.due(|checkout| {
        checkout.append(MANIFEST_PATH, "required-features = [\n    \"extra\",\n]\n");
    });
    assert_eq!(
        gained, changed,
        "a key with a hyphen and a value over lines"
    );

    let listed = manifest_with(&format!("{TABLE}required-features = [\n    \"one\",\n]\n"));
    let checkout = Checkout::new(&listed, "failover_unit");
    let element = checkout.due(|checkout| checkout.replace(MANIFEST_PATH, "\"one\"", "\"two\""));
    assert_eq!(element, changed, "one element of a value over lines");

    let indented = manifest_with(&format!(
        "{TABLE}\n  [package.metadata.docs]\n  all = true\n"
    ));
    let checkout = Checkout::new(&indented, "failover_unit");
    let below =
        checkout.due(|checkout| checkout.replace(MANIFEST_PATH, "all = true", "all = false"));
    assert_eq!(below, [NOT_DUE], "a table behind an indented header");

    let second = manifest_with(&format!("{TABLE}\n  [[test]]\n  name = \"other_unit\"\n"));
    let root = "crates/kestrike/tests/other_unit.rs";
    let checkout = Checkout::holding(&second, "other_unit", &[(root, "mod a;\n")]);
    let edited = checkout.due(|checkout| checkout.append(root, ITEM));
    assert_eq!(
        edited,
        due_plant("p-target", root),
        "the root of an indented table"
    );
}

#[test]
fn a_root_is_read_in_git_s_spelling_behind_a_bare_or_a_quoted_key() {
    for (name, path) in [
        (
            "a path with a dot step",
            "path = \"./src/failover_unit.rs\"",
        ),
        (
            "a path with a doubled slash",
            "path = \"src//failover_unit.rs\"",
        ),
        (
            "a path behind a quoted key",
            "\"path\" = \"src/failover_unit.rs\"",
        ),
    ] {
        let manifest = MANIFEST.replace("path = \"src/failover_unit.rs\"", path);
        assert_ne!(manifest, MANIFEST, "{name}");
        let checkout = Checkout::new(&manifest, "failover_unit");
        let edited = checkout.due(|checkout| checkout.append(TARGET_ROOT, ITEM));
        assert_eq!(edited, due_plant("p-target", TARGET_ROOT), "{name}");
    }
    let twice = manifest_with(&format!("{TABLE}path = \"src/net_unit.rs\"\n"));
    let checkout = Checkout::new(&twice, "failover_unit");
    let edited = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    let unread = "the manifest's table of the test target failover_unit cannot be read";
    assert_eq!(edited, due_plant("p-target", unread), "two paths");

    let directory = MANIFEST.replace("src/failover_unit.rs", "src/a");
    let checkout = Checkout::new(&directory, "failover_unit");
    let edited = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    assert_eq!(
        edited,
        due_plant("p-target", unread),
        "a path that names a directory"
    );

    let pathless = MANIFEST.replace("path = \"src/failover_unit.rs\"\n", "");
    let files = [
        (
            "crates/kestrike/tests/failover_unit.rs",
            "#[path = \"../src/a/mod.rs\"]\nmod a;\n",
        ),
        ("crates/kestrike/tests/failover_unit/main.rs/kept", ""),
    ];
    let checkout = Checkout::holding(&pathless, "failover_unit", &files);
    let edited = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    assert_eq!(
        edited,
        [NOT_DUE],
        "one default root that is a file and one that is a directory"
    );
}

#[test]
fn a_target_whose_root_or_proof_resolves_in_neither_tree_is_due_for_every_change_of_the_crate() {
    let unread = "the manifest's table of the test target failover_unit cannot be read";
    let absent = MANIFEST.replace("src/failover_unit.rs", "src/absent_unit.rs");
    let checkout = Checkout::new(&absent, "failover_unit");
    let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
    assert_eq!(
        proof,
        due_plant("p-target", TARGET_PROOF),
        "a root that is no file"
    );
    let library = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    assert_eq!(
        library,
        due_plant("p-target", unread),
        "a root that is no file"
    );

    let pathless = MANIFEST.replace("path = \"src/failover_unit.rs\"\n", "");
    let main = "crates/kestrike/tests/failover_unit/main.rs";
    let tree = "#[path = \"../../src/a/mod.rs\"]\nmod a;\n";
    let checkout = Checkout::holding(&pathless, "failover_unit", &[(main, tree)]);
    let edited = checkout.due(|checkout| checkout.append(main, ITEM));
    assert_eq!(
        edited,
        due_plant("p-target", main),
        "a root in a directory of the target's name"
    );
    let both = "crates/kestrike/tests/failover_unit.rs";
    let checkout = Checkout::holding(&pathless, "failover_unit", &[(main, tree), (both, tree)]);
    let library = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    assert_eq!(library, due_plant("p-target", unread), "two default roots");

    let empty = [(TARGET_ROOT, "")];
    let checkout = Checkout::holding(MANIFEST, "failover_unit", &empty);
    let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
    let nowhere = due_plant("p-target", "the proof's file was none and is none");
    assert_eq!(
        proof, nowhere,
        "a root that declares no module of the proof"
    );
}

#[test]
fn a_path_that_is_no_string_leaves_its_target_undecided() {
    let manifest = MANIFEST.replace("path = \"src/failover_unit.rs\"", "path = 0");
    assert_ne!(manifest, MANIFEST);
    let files = [("crates/kestrike/0", "mod a;\n")];
    let checkout = Checkout::holding(&manifest, "failover_unit", &files);
    let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
    assert_eq!(
        proof,
        due_plant("p-target", TARGET_PROOF),
        "the proof's file"
    );
    let library = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    let unread = "the manifest's table of the test target failover_unit cannot be read";
    assert_eq!(
        library,
        due_plant("p-target", unread),
        "a change of the library's root"
    );
}

#[test]
fn a_library_root_that_drops_the_tree_makes_the_plant_without_a_target_due_alone() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let dropped = checkout.due(|checkout| write(&checkout.path("crates/kestrike/src/lib.rs"), ""));
    let gone = format!("the proof's file was {LIBRARY_PROOF} and is none");
    assert_eq!(dropped, due_plant("p-library", &gone));
}

#[test]
fn a_target_that_is_no_string_is_an_undecided_target() {
    let manifest = manifest_with("[[test]]\nname = 7\n");
    let files = [
        (
            "crates/kestrike/tests/7.rs",
            "#[path = \"../src/b/mod.rs\"]\nmod a;\n",
        ),
        ("crates/kestrike/src/b/mod.rs", "mod unit_tests;\n"),
        (
            "crates/kestrike/src/b/unit_tests.rs",
            "#[test]\nfn two() {}\n",
        ),
    ];
    let checkout = Checkout::holding(&manifest, "failover_unit", &files);
    checkout.git(&["checkout", "--quiet", "base"]);
    let record = record("p-target", "a::unit_tests::two", None).replace('}', r#", "target": 7}"#);
    write(
        &checkout.path("verification/plants/p-target/plant.json"),
        record,
    );
    checkout.commit();
    let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, ITEM));
    assert_eq!(
        proof,
        due_plant("p-target", TARGET_PROOF),
        "the proof's file"
    );
    let library = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    let unread = "the manifest's table of the test target 7 cannot be read";
    assert_eq!(
        library,
        due_plant("p-target", unread),
        "a change of the library's root"
    );
}

#[test]
fn a_record_nested_past_the_reader_s_depth_makes_the_whole_store_due() {
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let record = "verification/plants/p-target/plant.json";
    let edited = checkout.due(|checkout| write(&checkout.path(record), "[".repeat(100_000)));
    let lines = [
        format!("due, the whole store: {record}"),
        String::from("run: bash scripts/rust-lane.sh plants"),
    ];
    assert_eq!(edited, lines);
}

#[test]
fn a_link_in_the_merge_base_and_a_path_nested_past_the_reader_s_depth_end_no_run() {
    let link = "crates/kestrike/tests/elsewhere";
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    checkout.git(&["checkout", "--quiet", "base"]);
    fs::create_dir(checkout.path("crates/kestrike/tests")).expect("the directory is made");
    std::os::unix::fs::symlink("/proc/self/environ", checkout.path(link))
        .expect("the link is made");
    checkout.commit();
    let edited = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    assert_eq!(
        edited,
        [NOT_DUE],
        "a link outside the sources at the merge base"
    );

    let nested = format!("path = {}", "[".repeat(100_000));
    let manifest = MANIFEST.replace("path = \"src/failover_unit.rs\"", &nested);
    let checkout = Checkout::new(&manifest, "failover_unit");
    let edited = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    let unread = "the manifest's table of the test target failover_unit cannot be read";
    assert_eq!(
        edited,
        due_plant("p-target", unread),
        "a path nested past the reader's depth"
    );
}

#[test]
fn a_fault_of_the_walk_ends_the_run_with_the_lane_s_error_line_and_no_verdict() {
    let test = "#[test]\nfn more() {}\n";
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    let (code, out, _) = checkout.ran(|checkout| {
        fs::remove_file(checkout.path("scripts/judge-rc11.py")).expect("the lexer's file goes");
        checkout.append(LIBRARY_PROOF, test);
        checkout.append(TARGET_PROOF, test);
    });
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(code, Some(1), "{out}");
    assert!(
        matches!(lines[..], [line] if line.starts_with("::error::rust-lane.sh failed at line ")),
        "{out}"
    );
}

#[test]
fn a_root_whose_lookup_fails_leaves_its_target_undecided_and_ends_no_run() {
    let long = format!("path = \"src/{}.rs\"", "a".repeat(300));
    let manifest = MANIFEST.replace("path = \"src/failover_unit.rs\"", &long);
    assert_ne!(manifest, MANIFEST);
    let checkout = Checkout::new(&manifest, "failover_unit");
    // The root's name is longer than a file name may be. An interpreter reports that as an error of
    // the root's lookup or as a file that is absent, and the rule reads an unread root either way.
    let edited = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    let unread = "the manifest's table of the test target failover_unit cannot be read";
    assert_eq!(edited, due_plant("p-target", unread));
}

#[test]
fn a_target_whose_root_is_a_link_is_due_for_every_change_of_the_crate() {
    let linked = Checkout::new(MANIFEST, "failover_unit");
    linked.git(&["checkout", "--quiet", "base"]);
    fs::remove_file(linked.path(TARGET_ROOT)).expect("the root's file goes");
    std::os::unix::fs::symlink("unit.rs", linked.path(TARGET_ROOT)).expect("the link is made");
    linked.commit();
    let behind = linked.due(|checkout| checkout.append("crates/kestrike/src/unit.rs", ITEM));
    let unread = "the manifest's table of the test target failover_unit cannot be read";
    assert_eq!(
        behind,
        due_plant("p-target", unread),
        "a change of the file the root's link leads to"
    );
    let outside = linked.due(|checkout| write(&checkout.path("notes.txt"), "a note\n"));
    assert_eq!(outside, [NOT_DUE], "a change outside the crate");

    let files = [(TARGET_ROOT, "mod a;\n")];
    let plain = Checkout::holding(MANIFEST, "failover_unit", &files);
    let root = plain.due(|checkout| checkout.append(TARGET_ROOT, ITEM));
    assert_eq!(
        root,
        due_plant("p-target", TARGET_ROOT),
        "a change of a root that is a regular file"
    );
}

#[test]
fn a_root_that_links_to_the_proof_s_file_of_the_library_s_walk_names_that_file() {
    let module = "#[test]\nfn proof() {}\n";
    let shared = format!("{module}\n#[path = \"support/a.rs\"]\nmod a;\n");
    let checkout = Checkout::new(MANIFEST, "failover_unit");
    checkout.git(&["checkout", "--quiet", "base"]);
    let source = checkout.path("crates/kestrike/src");
    fs::remove_dir_all(source.join("a")).expect("the module's directory goes");
    fs::remove_file(checkout.path(TARGET_ROOT)).expect("the root's file goes");
    write(&source.join("lib.rs"), "mod a;\n");
    write(&source.join("a.rs"), shared);
    write(&source.join("support/a.rs"), module);
    std::os::unix::fs::symlink("a.rs", checkout.path(TARGET_ROOT)).expect("the link is made");
    write(
        &checkout.path("verification/plants/p-target/plant.json"),
        record("p-target", "a::proof", Some("failover_unit")),
    );
    checkout.commit();
    let behind = checkout.due(|checkout| checkout.append("crates/kestrike/src/a.rs", ITEM));
    assert_eq!(
        behind,
        due_plant("p-target", "crates/kestrike/src/a.rs"),
        "a change of the file the root's link leads to"
    );
}

#[test]
fn a_table_with_a_quoted_key_that_is_no_path_takes_no_default_root() {
    let escaped = MANIFEST
        .replace("[package]\n", "[package]\nautotests = false\n")
        .replace(
            "path = \"src/failover_unit.rs\"",
            "\"pa\\u0074h\" = \"src/failover_unit.rs\"",
        );
    assert!(escaped.contains("autotests = false\n") && escaped.contains("\"pa\\u0074h\" = "));
    let default = "crates/kestrike/tests/failover_unit.rs";
    let shadow = [(default, "mod a {\n    mod unit_tests {}\n}\n")];
    let checkout = Checkout::holding(&escaped, "failover_unit", &shadow);
    let test = "#[test]\nfn more() {}\n";
    let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, test));
    assert_eq!(
        proof,
        due_plant("p-target", TARGET_PROOF),
        "a change of the proof's file the table's root reaches"
    );
    let library = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    let unread = "the manifest's table of the test target failover_unit cannot be read";
    assert_eq!(
        library,
        due_plant("p-target", unread),
        "a change of the library's root"
    );

    let plain = MANIFEST.replace("path = \"src/failover_unit.rs\"\n", "");
    assert_ne!(plain, MANIFEST);
    let real = [(default, "#[path = \"../src/a/mod.rs\"]\nmod a;\n")];
    let checkout = Checkout::holding(&plain, "failover_unit", &real);
    let root = checkout.due(|checkout| checkout.append(default, ITEM));
    assert_eq!(
        root,
        due_plant("p-target", default),
        "a default root of a plain table"
    );
    let library = checkout.due(|checkout| checkout.append("crates/kestrike/src/lib.rs", ITEM));
    assert_eq!(
        library,
        [NOT_DUE],
        "a change of the library's root beside a default root"
    );
}

#[test]
fn a_comment_s_text_behind_a_unicode_line_separator_stays_a_comment() {
    let noted = MANIFEST
        .replace("[package]\n", "[package]\nautotests = false\n")
        .replace(
            "path = \"src/failover_unit.rs\"",
            "# a note\u{2028}path = \"tests/shadow.rs\"",
        );
    assert!(noted.contains("autotests = false\n") && noted.contains("\u{2028}path = "));
    let files = [
        (
            "crates/kestrike/tests/failover_unit.rs",
            "#[path = \"../src/a/mod.rs\"]\nmod a;\n",
        ),
        (
            "crates/kestrike/tests/shadow.rs",
            "mod a {\n    mod unit_tests {}\n}\n",
        ),
    ];
    let checkout = Checkout::holding(&noted, "failover_unit", &files);
    let test = "#[test]\nfn more() {}\n";
    let proof = checkout.due(|checkout| checkout.append(TARGET_PROOF, test));
    assert_eq!(proof, due_plant("p-target", TARGET_PROOF));
}
