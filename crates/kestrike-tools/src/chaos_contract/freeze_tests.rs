use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::process::Command;

use super::{Listed, frozen_build, frozen_files, listed, parsed, walked};
use crate::chaos_contract::tools::{PACKAGE, digest_of};
use crate::json::{Text, Value};
use crate::paths::tests::Scratch;

#[test]
fn digest_of_over_the_checkout_s_files_is_the_build_s_digest() {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for library in ["chaos_harness", "chaos_judges"] {
        let files = crate::judges::files(library).expect("the build lists the library");
        let mut asked = Vec::new();
        let read = |path: &str| {
            asked.push(path.to_owned());
            std::fs::read(top.join(path)).ok()
        };
        assert_eq!(
            digest_of(files, read).as_deref(),
            crate::judges::digest(library),
            "{library}"
        );
        assert_eq!(asked.len(), files.len());
        assert!(
            asked
                .iter()
                .all(|path| !path.split('/').any(|part| part == "..")),
            "{asked:?}"
        );
        for below in [
            "Cargo.lock",
            "Cargo.toml",
            "crates/kestrike-tools/Cargo.toml",
        ] {
            assert!(asked.iter().any(|path| path == below), "{below}");
        }
        assert_eq!(
            crate::judges::tree_digest(library, &top).ok().as_deref(),
            crate::judges::digest(library),
            "{library}"
        );
        assert_eq!(digest_of(files, |_| None), None);
    }
}

fn entry(mode: &str) -> Listed {
    Listed {
        mode: Text::from(mode),
        id: Text::from("0000000000000000000000000000000000000000"),
    }
}

/// `built` maps each path of `judges::files(library)` below the repository's top to an entry of
/// mode `100644` with an all-zero object id.
fn built(library: &str) -> BTreeMap<Text, Listed> {
    let files = crate::judges::files(library).expect("the build lists the library");
    files
        .iter()
        .map(|path| (Text::from(crate::judges::below_top(path)), entry("100644")))
        .collect()
}

#[test]
fn the_frozen_files_are_the_listing_s_files_under_the_build_s_selection() {
    for library in ["chaos_harness", "chaos_judges"] {
        let files = crate::judges::files(library).expect("the build lists the library");
        let home = format!("{PACKAGE}/src/{library}");
        let mut blobs = built(library);
        assert_eq!(
            frozen_files(&blobs, library).expect("the build's own listing"),
            files,
            "{library}"
        );
        let added = format!("src/{library}/added_at_the_freeze.rs");
        let passed = [
            (format!("{home}/a_tests.rs"), "100644"),
            (format!("{home}/a_support.rs"), "100644"),
            (format!("{home}/rows_recorded.json"), "100644"),
            (format!("{home}/recorded_rows.json"), "100644"),
            (format!("{home}/notes.md"), "100644"),
            (format!("{home}/.hidden/inner.rs"), "100644"),
            (format!("{home}/.linked.rs"), "120000"),
            (format!("{PACKAGE}/src/other/a.rs"), "100644"),
            (format!("{PACKAGE}/tests/linked.rs"), "120000"),
            (format!("src/{library}/outside_the_package.rs"), "100644"),
            (format!("{PACKAGE}/{added}"), "100755"),
        ];
        for (path, mode) in &passed {
            blobs.insert(Text::from(path.as_str()), entry(mode));
        }
        let mut wider: Vec<String> = files.iter().map(|path| (*path).to_owned()).collect();
        wider.push(added.clone());
        wider.sort_unstable();
        assert_eq!(
            frozen_files(&blobs, library).expect("a listing with one more hashed file"),
            wider,
            "{library}"
        );
        let own = files
            .iter()
            .find(|path| path.starts_with(&format!("src/{library}/")))
            .expect("a hashed file of the library's directory");
        blobs.remove(&Text::from(format!("{PACKAGE}/{own}")));
        wider.retain(|path| path != own);
        assert_eq!(
            frozen_files(&blobs, library).expect("a listing with one hashed file fewer"),
            wider,
            "{library}"
        );
    }
}

#[test]
fn the_frozen_files_refuse_a_listing_the_build_script_stops_at() {
    let library = "chaos_judges";
    let home = format!("{PACKAGE}/src/{library}");
    let refused = |path: Text, mode: &str| {
        let mut blobs = built(library);
        blobs.insert(path, entry(mode));
        let error = frozen_files(&blobs, library).expect_err("the build script stops");
        assert!(!error.unhashed(), "{error}");
        error.to_string()
    };
    let link = refused(Text::from(format!("{home}/linked.md")), "120000");
    assert!(
        link.ends_with("neither a regular file nor a directory"),
        "{link}"
    );
    let module = refused(
        Text::from(format!("{PACKAGE}/src/chaos_contract/sub")),
        "160000",
    );
    assert!(
        module.starts_with(&format!("{PACKAGE}/src/chaos_contract/sub: ")),
        "{module}"
    );
    let shared = refused(Text::from(format!("{PACKAGE}/build.rs")), "120000");
    assert!(
        shared.ends_with("the hashed file is no regular file"),
        "{shared}"
    );
    let folder = refused(Text::from(format!("{PACKAGE}/build.rs/inner.rs")), "100644");
    assert_eq!(
        folder,
        format!("{PACKAGE}/build.rs: the hashed file is no regular file")
    );
    let spelled = refused(Text::from(format!("{home}/a\\b.rs")), "100644");
    assert!(spelled.contains("a hashed path is UTF-8"), "{spelled}");
    for (at, mode) in [
        ("src/chaos_replay", "120000"),
        ("src/chaos_replay", "160000"),
        ("src/chaos_judges", "120000"),
        ("src", "120000"),
        ("src/fixtures", "120000"),
    ] {
        let stood = refused(Text::from(format!("{PACKAGE}/{at}")), mode);
        assert!(
            stood.ends_with("a directory above a hashed file is a link or another entry"),
            "{at}: {stood}"
        );
    }
    let mut blobs = built(library);
    blobs.retain(|path, _| {
        !path
            .to_string()
            .starts_with(&format!("{PACKAGE}/src/chaos_replay/"))
    });
    let absent = frozen_files(&blobs, library).expect_err("a shared directory is absent");
    assert!(!absent.unhashed(), "{absent}");
    assert!(
        absent
            .to_string()
            .starts_with(&format!("{PACKAGE}/src/chaos_replay: ")),
        "{absent}"
    );
    let bytes = [home.as_bytes(), b"/\xff.rs"].concat();
    let encoded = refused(Text::from_os(OsStr::from_bytes(&bytes)), "100644");
    assert!(encoded.contains("a hashed path is UTF-8"), "{encoded}");
    let mut blobs = built(library);
    blobs.retain(|path, _| !path.to_string().starts_with(&format!("{home}/")));
    let empty = frozen_files(&blobs, library).expect_err("the freeze holds no library");
    assert!(empty.unhashed(), "{empty}");
    let unknown = frozen_files(&built(library), "chaos_contract").expect_err("no judge");
    assert!(!unknown.unhashed(), "{unknown}");
}

fn git(root: &Path, words: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(words)
        .env_clear()
        .envs([
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/nonexistent"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_AUTHOR_NAME", "freeze"),
            ("GIT_AUTHOR_EMAIL", "freeze@example.invalid"),
            ("GIT_COMMITTER_NAME", "freeze"),
            ("GIT_COMMITTER_EMAIL", "freeze@example.invalid"),
        ])
        .output()
        .expect("git starts");
    assert!(output.status.success(), "git {words:?}: {output:?}");
    output.stdout
}

/// `committed` and the freeze check use the same parser for Git tree listings.
fn committed(root: &Path) -> (OsString, BTreeMap<Text, Listed>) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "--allow-empty", "-m", "freeze"]);
    let id = git(root, &["rev-parse", "HEAD"]);
    let id = OsString::from(String::from_utf8_lossy(&id).trim().to_owned());
    let listing = git(root, &["ls-tree", "-r", "-z", "HEAD"]);
    (id, parsed(&listing).expect("a listing of whole records"))
}

#[test]
fn a_frozen_build_is_the_digest_of_the_commit_s_own_hashed_files() {
    let library = "chaos_harness";
    let scratch = Scratch::new("chaos-contract-frozen-build");
    let root = scratch.0.as_path();
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = crate::judges::files(library).expect("the build lists the harness");
    for path in files {
        let to = root.join(crate::judges::below_top(path));
        std::fs::create_dir_all(to.parent().expect("a hashed file stands in a directory"))
            .expect("the library's directory");
        std::fs::copy(package.join(path), &to).expect("a hashed file of the harness");
    }
    git(root, &["init", "-q", "-b", "main"]);
    let environ: crate::environ::Environ =
        vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let frozen = |(commit, blobs): &(OsString, BTreeMap<Text, Listed>)| {
        frozen_build(&environ, root, commit, blobs, library).expect("git answers")
    };
    let of = |digest: &str| Some(Value::String(Text::from(digest)));
    let read = |path: &str| std::fs::read(root.join(path)).ok();
    let build = crate::judges::digest(library).expect("the build hashes the harness");
    let first = committed(root);
    assert_eq!(frozen(&first), of(build));
    assert_eq!(
        crate::judges::tree_digest(library, root).ok().as_deref(),
        Some(build)
    );

    let own = files
        .iter()
        .find(|path| path.starts_with(&format!("src/{library}/")))
        .expect("a hashed file of the library's directory");
    let mut narrow = (first.0.clone(), BTreeMap::new());
    for (path, listed) in &first.1 {
        if *path != Text::from(format!("{PACKAGE}/{own}")) {
            let (mode, id) = (listed.mode.clone(), listed.id.clone());
            narrow.1.insert(path.clone(), Listed { mode, id });
        }
    }
    assert_eq!(frozen(&narrow), None, "frozen paths that leave a file out");

    std::fs::write(root.join(PACKAGE).join(own), b"changed in the checkout\n")
        .expect("a hashed file changes in the checkout alone");
    assert_ne!(digest_of(files, read).as_deref(), Some(build));
    assert_eq!(frozen(&first), of(build), "the commit's blobs are hashed");
    git(root, &["checkout", "-q", "--", "."]);

    let link = root.join(PACKAGE).join(format!("src/{library}/linked.md"));
    std::os::unix::fs::symlink("nowhere", &link).expect("a link in the library's directory");
    assert_eq!(frozen(&committed(root)), Some(Value::Null));
    std::fs::remove_file(&link).expect("the link leaves");
    let lock = root.join("Cargo.lock");
    let locked = std::fs::read(&lock).expect("the lock file is a build input of the harness");
    std::fs::remove_file(&lock).expect("the lock file leaves");
    std::os::unix::fs::symlink("nowhere", &lock).expect("a link at a build input");
    assert_eq!(frozen(&committed(root)), Some(Value::Null));
    std::fs::remove_file(&lock).expect("the link leaves");
    std::fs::write(&lock, locked).expect("the lock file stands again");
    let mut unread = (first.0.clone(), BTreeMap::new());
    for path in first.1.keys() {
        unread.1.insert(path.clone(), entry("100644"));
    }
    assert_eq!(frozen(&unread), Some(Value::Null), "blobs Git cannot read");

    let added = format!("src/{library}/added_at_the_freeze.rs");
    std::fs::write(
        root.join(PACKAGE).join(&added),
        b"pub const ADDED: u8 = 1;\n",
    )
    .expect("the freeze holds one more hashed file");
    std::fs::write(
        root.join(PACKAGE)
            .join(format!("src/{library}/added_tests.rs")),
        b"",
    )
    .expect("the freeze holds one more test file");
    let mut wider: Vec<String> = files.iter().map(|path| (*path).to_owned()).collect();
    wider.push(added);
    wider.sort_unstable();
    let widened = digest_of(&wider, read).expect("each file reads");
    assert_ne!(widened, build);
    assert_eq!(frozen(&committed(root)), of(&widened));
    assert_eq!(
        crate::judges::tree_digest(library, root).ok(),
        Some(widened)
    );

    std::fs::remove_file(root.join(PACKAGE).join(own)).expect("the freeze lacks a hashed file");
    wider.retain(|path| path != own);
    let narrowed = digest_of(&wider, read).expect("each file reads");
    assert_eq!(frozen(&committed(root)), of(&narrowed));

    let locked = std::fs::read(&lock).expect("the lock file stands");
    std::fs::remove_file(&lock).expect("the freeze lacks a build input");
    assert_eq!(frozen(&committed(root)), None, "an absent build input");
    std::fs::create_dir(&lock).expect("a directory at a build input");
    std::fs::write(lock.join("inner"), b"inner\n").expect("a file in it");
    assert_eq!(frozen(&committed(root)), None, "a directory at an input");
    std::fs::remove_dir_all(&lock).expect("the directory leaves");
    std::fs::write(&lock, locked).expect("the lock file stands again");
    let (scripts, real) = (root.join("scripts"), root.join("real-scripts"));
    std::fs::rename(&scripts, &real).expect("the launcher's directory moves");
    std::os::unix::fs::symlink("real-scripts", &scripts).expect("a link above a build input");
    assert_eq!(frozen(&committed(root)), None, "a link above an input");
    std::fs::remove_file(&scripts).expect("the link leaves");
    std::fs::rename(&real, &scripts).expect("the launcher's directory stands again");
    assert_eq!(frozen(&committed(root)), of(&narrowed));
    let legacy = root.join(".cargo/config");
    std::fs::write(&legacy, b"[build]\n").expect("the name Cargo reads first");
    let held = committed(root);
    assert_eq!(frozen(&held), Some(Value::Null), "a file at .cargo/config");
    let narrow = (held.0.clone(), BTreeMap::new());
    assert_eq!(frozen(&narrow), Some(Value::Null), "with no frozen path");
    std::fs::remove_file(&legacy).expect("the file leaves");
    std::fs::create_dir(&legacy).expect("a directory at the name");
    std::fs::write(legacy.join("inner"), b"inner\n").expect("a file in it");
    assert_eq!(frozen(&committed(root)), Some(Value::Null));
    std::fs::remove_dir_all(&legacy).expect("the directory leaves");
    assert_eq!(frozen(&committed(root)), of(&narrowed));

    assert!(files.contains(&"build.rs"));
    std::fs::remove_file(root.join(PACKAGE).join("build.rs"))
        .expect("the freeze lacks a shared file of the package");
    assert_eq!(frozen(&committed(root)), None);

    std::fs::remove_dir_all(root.join(PACKAGE).join(format!("src/{library}")))
        .expect("the freeze lacks the library's directory");
    assert_eq!(frozen(&committed(root)), None);
}

#[test]
fn a_library_is_kept_where_frozen_paths_cover_each_of_its_hashed_files() {
    use crate::chaos_contract::tools::kept;
    for library in ["chaos_harness", "chaos_judges"] {
        let files = crate::judges::files(library).expect("the build lists the library");
        let every: Vec<Text> = files
            .iter()
            .map(|path| Text::from(crate::judges::below_top(path)))
            .collect();
        assert!(kept(library, &every), "{library}");
        let inputs = crate::judges::inputs(library).expect("the build lists the inputs");
        assert_eq!(inputs.len(), 5);
        for left_out in inputs
            .iter()
            .chain(["build.rs", "Cargo.toml", "src/lib.rs"].iter())
        {
            let below = Text::from(crate::judges::below_top(left_out));
            let rest: Vec<Text> = every
                .iter()
                .filter(|path| **path != below)
                .cloned()
                .collect();
            assert_eq!(rest.len() + 1, every.len(), "{left_out}");
            assert!(!kept(library, &rest), "{library}: {left_out}");
        }
        assert!(!kept(library, &[]), "{library}");
    }
    let tops = [
        "crates/",
        ".cargo/",
        ".github/",
        "Cargo.lock",
        "Cargo.toml",
        "scripts/",
    ]
    .map(Text::from);
    assert!(!kept("chaos_contract", &tops));
    assert!(kept("chaos_judges", &tops));
    assert!(!kept("chaos_judges", &tops[..1]), "the build inputs");
}

#[test]
fn a_walk_ends_where_python_passes_its_recursion_limit() {
    let scratch = Scratch::new("chaos-contract-freeze");
    let top = scratch.0.join("deep");
    let mut deepest = top.clone();
    for _ in 0..992 {
        deepest.push("a");
    }
    std::fs::create_dir_all(&deepest).expect("992 directories below the entry");
    std::fs::write(deepest.join("f"), b"").expect("a file at the last level");
    let entry = Text::from("deep");
    let mut found = BTreeSet::new();
    walked(&top, &entry, 0, &mut found).expect("992 levels walk");
    let name = format!("deep{}/f", "/a".repeat(992));
    assert_eq!(
        found.into_iter().collect::<Vec<Text>>(),
        [Text::from(name.as_str())]
    );
    std::os::unix::fs::symlink("/", deepest.join("l")).expect("a link to a directory");
    let refused = walked(&top, &entry, 0, &mut BTreeSet::new()).expect_err("a directory there");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: RecursionError: maximum \
         recursion depth exceeded while calling a Python object"
    );
    std::fs::remove_file(deepest.join("l")).expect("the link leaves");
    std::fs::remove_file(deepest.join("f")).expect("the file leaves");
    std::fs::remove_dir(&deepest).expect("the last level leaves");
    deepest.pop();
    std::os::unix::fs::symlink("/", deepest.join("l")).expect("a link to a directory");
    let mut found = BTreeSet::new();
    walked(&top, &entry, 0, &mut found).expect("a link at level 991 is a file of the walk");
    assert_eq!(found.len(), 1);
}

#[test]
fn a_listing_record_reads_its_words_over_the_whole_record_and_refuses_fewer_than_three() {
    let read = |record: &str| {
        listed(&Text::from(record))
            .map(|(path, mode, id)| [path, mode, id].map(|text| text.to_string()))
    };
    assert_eq!(
        read("100644 blob abc\tpath with space").expect("a record"),
        ["path with space", "100644", "abc"].map(String::from)
    );
    assert_eq!(
        read("100644 blob\tx y").expect("a record whose path gives the third word"),
        ["x y", "100644", "x"].map(String::from)
    );
    let refused = read("100644\tx").expect_err("two words");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: IndexError: list index out of range"
    );
}

#[test]
fn a_listing_record_cuts_its_path_at_the_first_tab_and_takes_three_words() {
    let read = |record: &str| {
        listed(&Text::from(record))
            .map(|(path, mode, id)| [path, mode, id].map(|text| text.to_string()))
    };
    assert_eq!(
        read("100644 blob abc\tdir\tname").expect("a path that holds a tab"),
        ["dir\tname", "100644", "abc"].map(String::from)
    );
    assert_eq!(
        read("100644 blob\tx").expect("three words"),
        ["x", "100644", "x"].map(String::from)
    );
}

/// Each position is the one in the `UnicodeEncodeError` of `os.lstat(Path(root) / path)` under
/// Python 3.9.25 and UTF-8, the codec of this executable, which refuses U+D800.
#[test]
fn below_counts_the_root_s_text_in_the_position_of_a_path_the_codec_refuses() {
    use super::below;

    let path = Text::from_code_points([0x74, 0x2f, 0xd800]).expect("a lone surrogate");
    let refused = |root: &str| {
        let refusal = below(Path::new(root), &path).expect_err("a path without bytes");
        refusal.line().to_string()
    };
    let words = |position: usize| {
        format!(
            "validate_contract: the check itself failed and decided nothing: \
             UnicodeEncodeError: 'utf-8' codec can't encode character '\\ud800' in position \
             {position}: surrogates not allowed"
        )
    };
    for (root, position) in [
        (".", 2),
        ("tree", 7),
        ("../tree", 10),
        ("/", 3),
        ("//", 4),
        ("r\u{e9}", 5),
    ] {
        assert_eq!(refused(root), words(position), "{root}");
    }
    let plain = below(Path::new("tree"), &Text::from("t/a")).expect("a path with bytes");
    assert_eq!(plain, Path::new("tree/t/a"));
}

/// The validator's digest of a commit, `tree_digest`, the judge tool's `tree_digest_reserving`
/// and `digest_of` agree on each tree, and on the checkout's files they give the build's digest.
#[test]
fn each_reader_of_a_tree_gives_one_digest_for_each_change_of_a_projected_input() {
    use crate::judges::{TreeError, tree_digest, tree_digest_reserving};
    let library = "chaos_judges";
    let scratch = Scratch::new("chaos-contract-projected-inputs");
    let root = scratch.0.as_path();
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = crate::judges::files(library).expect("the build lists the judges");
    for path in files {
        let to = root.join(crate::judges::below_top(path));
        std::fs::create_dir_all(to.parent().expect("a hashed file stands in a directory"))
            .expect("the library's directory");
        std::fs::copy(package.join(path), &to).expect("a hashed file of the judges");
    }
    git(root, &["init", "-q", "-b", "main"]);
    let environ: crate::environ::Environ =
        vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let read = |path: &str| std::fs::read(root.join(path)).ok();
    let reason = |row: &str, refused: Result<String, TreeError>| match refused {
        Err(TreeError::Entry { reason, .. }) => reason,
        other => panic!("{row}: {other:?}"),
    };
    let agreed = |row: &str| -> Result<String, &'static str> {
        let (commit, blobs) = committed(root);
        let frozen = frozen_build(&environ, root, &commit, &blobs, library).expect("git answers");
        let tree = tree_digest(library, root);
        let reserving = tree_digest_reserving(library, root);
        let listed = digest_of(files, read);
        let Ok(digest) = tree else {
            assert_eq!(frozen, Some(Value::Null), "{row}: the commit");
            assert_eq!(listed, None, "{row}: the lines");
            let refused = reason(row, tree);
            assert_eq!(reason(row, reserving), refused, "{row}: the judge tool");
            return Err(refused);
        };
        let text = Value::String(Text::from(digest.as_str()));
        assert_eq!(frozen, Some(text), "{row}: the commit");
        assert_eq!(
            reserving.ok().as_deref(),
            Some(digest.as_str()),
            "{row}: the judge tool"
        );
        assert_eq!(listed.as_deref(), Some(digest.as_str()), "{row}: the lines");
        Ok(digest)
    };
    let build = crate::judges::digest(library).expect("the build hashes the judges");
    assert_eq!(agreed("the checkout's files").as_deref(), Ok(build));

    let lock = root.join("Cargo.lock");
    let workflow = root.join(".github/workflows/agent-checks.yml");
    let locked = std::fs::read_to_string(&lock).expect("the lock file");
    let pinned = std::fs::read_to_string(&workflow).expect("the workflow");
    let with = |text: &str, from: &str, to: &str| {
        assert!(text.contains(from), "{from:?}");
        text.replacen(from, to, 1)
    };
    let member = "name = \"campaign-monitor\"\nversion = \"0.1.0\"\ndependencies = [\n";
    let tools = "name = \"kestrike-tools\"\nversion = \"0.1.0\"\ndependencies = [\n";
    let added = "\n[[package]]\nname = \"added\"\nversion = \"0.1.0\"\n";
    let sha2 = "name = \"sha2\"\nversion = \"0.11.3\"\n";
    let behind = &locked[locked.find(sha2).expect("the entry of sha2") + sha2.len()..];
    let mut lines = behind.split_inclusive('\n');
    let (source, checksum) = (
        lines.next().expect("its source"),
        lines.next().expect("its checksum"),
    );
    assert!(source.starts_with("source = ") && checksum.starts_with("checksum = \""));
    let checked = format!("{sha2}{source}{checksum}");
    let outside = [
        (
            "a line in another member's list",
            &lock,
            with(&locked, member, &format!("{member} \"sha2 0.11.3\",\n")),
        ),
        ("an entry no list names", &lock, format!("{locked}{added}")),
        (
            "a comment in the lock file",
            &lock,
            format!("# a comment\n{locked}"),
        ),
        (
            "a job in the workflow",
            &workflow,
            format!("{pinned}\n# a job follows\n"),
        ),
    ];
    for (row, file, text) in &outside {
        std::fs::write(file, text).expect("the input changes");
        assert_eq!(agreed(row).as_deref(), Ok(build), "{row}");
    }
    std::fs::write(&lock, &locked).expect("the lock file stands again");
    std::fs::write(&workflow, &pinned).expect("the workflow stands again");

    let inside = [
        (
            "a line in the tools package's list",
            &lock,
            with(&locked, tools, &format!("{tools} \"sha2 0.10.9\",\n")),
        ),
        (
            "a reached entry's version",
            &lock,
            locked
                .replace("sha2 0.11.3", "sha2 0.11.4")
                .replace(sha2, "name = \"sha2\"\nversion = \"0.11.4\"\n"),
        ),
        (
            "a reached entry's checksum",
            &lock,
            with(
                &locked,
                &checked,
                &format!("{sha2}{source}{}", checksum.replacen('"', "\"0", 1)),
            ),
        ),
        (
            "the lock file's version",
            &lock,
            with(&locked, "\nversion = 4\n", "\nversion = 3\n"),
        ),
        (
            "the pin",
            &workflow,
            with(&pinned, "STABLE: \"", "STABLE: \"0"),
        ),
    ];
    let mut seen = BTreeSet::from([build.to_owned()]);
    for (row, file, text) in &inside {
        std::fs::write(file, text).expect("the input changes");
        let moved = agreed(row).unwrap_or_else(|refused| panic!("{row}: {refused}"));
        assert!(seen.insert(moved), "{row}: the digest stayed");
        std::fs::write(&lock, &locked).expect("the lock file stands again");
        std::fs::write(&workflow, &pinned).expect("the workflow stands again");
    }

    let ambiguous = with(
        &locked,
        " \"sha2 0.11.3\",\n \"signal-hook\",",
        " \"sha2\",\n \"signal-hook\",",
    );
    let refused = [
        (
            "a reached path source",
            &lock,
            with(&locked, &checked, sha2),
            "no checksum",
        ),
        (
            "a reached source with no checksum",
            &lock,
            with(&locked, &checked, &format!("{sha2}{source}")),
            "no checksum",
        ),
        (
            "an ambiguous dependency string",
            &lock,
            ambiguous,
            "ambiguous",
        ),
        (
            "an ambiguous string in another member's list",
            &lock,
            with(&locked, member, &format!("{member} \"sha2\",\n")),
            "ambiguous",
        ),
        (
            "a metadata table",
            &lock,
            format!("{locked}\n[metadata]\n"),
            "[metadata]",
        ),
        (
            "no pin",
            &workflow,
            pinned.replace("STABLE: \"", "UNSTABLE: \""),
            "no single STABLE",
        ),
    ];
    for (row, file, text, word) in &refused {
        std::fs::write(file, text).expect("the input changes");
        let refused = agreed(row).expect_err(row);
        assert!(refused.contains(word), "{row}: {refused}");
        std::fs::write(&lock, &locked).expect("the lock file stands again");
        std::fs::write(&workflow, &pinned).expect("the workflow stands again");
    }
    assert_eq!(agreed("the checkout's files again").as_deref(), Ok(build));
}
