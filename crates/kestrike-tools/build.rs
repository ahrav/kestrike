//! The tool table and the case list of the `tools` test come from listings of `src/tools/` and `tests/`,
//! so adding a tool's or a case's files registers it.
//!
//! `OUT_DIR/tools.rs` declares one module for each tool root under `src/tools/` and ends with a `tools!`
//! call with the tool identifiers in entry-name order. `OUT_DIR/cases.rs` declares one module for each case
//! under `tests/` and the constant `CASES`, the entry names listed. An entry is `<id>.rs`, a regular file,
//! or `<id>/`, a directory that holds a regular file `mod.rs`, where `<id>` matches `[a-z][a-z0-9_]*`.
//! Each declaration's `#[path]` is the absolute path of the module's source file: `<id>.rs`, or
//! `<id>/mod.rs` for a directory entry.
//!
//! The script checks directories, links to directories, and entries matching `*.rs` of `src/tools/` and
//! `tests/` when the first byte of the entry's name differs from `.`. The script requires each checked
//! entry to match `<id>.rs` or `<id>/`. The script stops the build on the first mismatch and reports the
//! entry's path. The script checks entries in ascending order of their names' bytes, so for a fixed set of
//! failing candidates it reports the same path regardless of directory enumeration order. The script reads
//! listings and file types and the bytes of the files `judges` hashes, so an untracked file counts as a
//! tracked one does. It writes only under `OUT_DIR`.
//!
//! `OUT_DIR/judges.rs` holds `JUDGES`, each judge's name, digest and hashed paths, `TEST_ONLY_PATHS`,
//! `PRODUCTION_PATHS`, and the chaos judges' names, shared directories, shared files and build inputs.
//! A digest is the SHA-256 of one line per hashed file in ascending byte order of the paths: the file's
//! SHA-256 in lowercase hexadecimal, two spaces, the path and a line feed. A path leads from the package's
//! directory, so the path of a build input above it begins with `../../`. The script watches each hashed
//! file by its own path, so an edit under a judge's directory reruns it when the edit changes a hashed file.
//! Within `src/<judge>/`, `judges` hashes the `.rs` and `.json` files for which `test_named` returns
//! `false`; `TEST_ONLY` excludes paths and `PRODUCTION` includes them. A judge of `CHAOS_JUDGES` hashes
//! the directories of `CHAOS_DIRECTORIES` the same way, the files of `CHAOS_FILES`, this script, the
//! crate's root and the package's manifest among them, and the build inputs of `CHAOS_INPUTS`.
//! Two of those inputs enter a digest line as the SHA-256 of a projection that `projection` reads
//! from the file: the lock file as the closure of the tools package, and the workflow as the
//! launcher's pin line.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[path = "src/chaos_contract/projection.rs"]
mod projection;

/// For a directory module, `entry` names the directory and `root` is the absolute path of its `mod.rs`;
/// for a file module, both name the file.
struct Module {
    entry: String,
    id: String,
    root: String,
}

fn main() -> ExitCode {
    match write_lists() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("kestrike-tools build script: {message}");
            ExitCode::FAILURE
        }
    }
}

fn write_lists() -> Result<(), String> {
    let package = PathBuf::from(variable("CARGO_MANIFEST_DIR")?);
    let out = PathBuf::from(variable("OUT_DIR")?);
    for directory in ["src/tools", "tests"] {
        println!(
            "cargo::rerun-if-changed={}",
            package.join(directory).display()
        );
    }
    let moved = format!(
        "const _: () = assert!(same(env!(\"CARGO_MANIFEST_DIR\"), {:?}), \"the package moved after its \
         build script ran; remove the build directory\");\n",
        package.to_str().expect("CARGO_MANIFEST_DIR reads as UTF-8")
    );

    let tools = list(&package.join("src/tools"), "mod.rs", &["std", "tests"])?;
    let mut text = moved.clone();
    for tool in &tools {
        text.push_str(&format!(
            "#[path = {:?}]\npub mod {};\n",
            tool.root, tool.id
        ));
    }
    let ids: Vec<&str> = tools.iter().map(|tool| tool.id.as_str()).collect();
    text.push_str(&format!("tools!({});\n", ids.join(", ")));
    write(&out.join("tools.rs"), &text)?;

    let cases = list(&package.join("tests"), "tools.rs", &["std", "tools"])?;
    let mut text = moved;
    for case in &cases {
        text.push_str(&format!("#[path = {:?}]\nmod {};\n", case.root, case.id));
    }
    let entries: Vec<String> = cases
        .iter()
        .map(|case| format!("{:?}", case.entry))
        .collect();
    text.push_str(&format!(
        "const CASES: &[&str] = &[{}];\n",
        entries.join(", ")
    ));
    write(&out.join("cases.rs"), &text)?;
    write(&out.join("judges.rs"), &judges(&package)?)
}

/// The judges in ascending order of their names' bytes, which is the order of `OUT_DIR/judges.rs`.
const JUDGES: [&str; 18] = [
    "acceptance",
    "chaos_harness",
    "chaos_judges",
    "control_text",
    "hardware_lane",
    "hit_gate",
    "judge_quint",
    "kani",
    "measurement_frame",
    "readiness",
    "recovery_packages",
    "scan_barriers",
    "scan_tag_compare",
    "selector",
    "sizing_worksheet",
    "test_run",
    "tla_check",
    "verify_receipts",
];

/// Files that test code alone reads, named `*.rs` or `*.json`, for which `test_named` is false.
const TEST_ONLY: &[&str] = &[
    "src/hardware_lane/committed-rows.json",
    "src/hardware_lane/copies.json",
    "src/measurement_frame/replay.rs",
    "src/measurement_frame/tracked_tree.rs",
    "src/recovery_packages/filled.rs",
];

/// Production files that the name rule of `judges` leaves out: `test_named` holds for the name, or the
/// name ends in neither `.rs` nor `.json`.
const PRODUCTION: &[&str] = &["src/readiness/folds_recorded.json", "src/test_run/help.md"];

/// The judges of the chaos tools. Each one's digest covers its own directory, the directories of
/// `CHAOS_DIRECTORIES` with the same `.rs` and `.json` filter and the same `test_named`, `TEST_ONLY`
/// and `PRODUCTION` rules, the files of `CHAOS_FILES` and the build inputs of `CHAOS_INPUTS`.
const CHAOS_JUDGES: &[&str] = &["chaos_harness", "chaos_judges"];

const CHAOS_DIRECTORIES: &[&str] = &[
    "src/chaos_contract",
    "src/chaos_harness",
    "src/chaos_judges",
    "src/chaos_replay",
];

/// Each entry names a regular file outside `CHAOS_DIRECTORIES` and satisfies the path checks of
/// `shared_file`. The case `judge_digests::the_chaos_judges_hash_what_the_chaos_tools_reach` holds the
/// list to the files the chaos tools reach, with the package's manifest `Cargo.toml` and the crate's
/// root `src/lib.rs`.
const CHAOS_FILES: &[&str] = &[
    "Cargo.toml",
    "build.rs",
    "src/args.rs",
    "src/bounded_start.rs",
    "src/classes.rs",
    "src/cpuinfo.rs",
    "src/decimal.rs",
    "src/environ.rs",
    "src/fixtures/args.rs",
    "src/fixtures/case.rs",
    "src/fixtures/mod.rs",
    "src/fixtures/quint.rs",
    "src/fixtures/write.rs",
    "src/git.rs",
    "src/hardware_lane/constants.rs",
    "src/hardware_lane/mod.rs",
    "src/hook/failure.rs",
    "src/hook/guard.rs",
    "src/hook/members.rs",
    "src/hook/mod.rs",
    "src/hook/plan.rs",
    "src/hook/reads.rs",
    "src/hook/table.rs",
    "src/host_stop_controller/fault.rs",
    "src/host_stop_controller/mod.rs",
    "src/json.rs",
    "src/judges.rs",
    "src/lib.rs",
    "src/links/mod.rs",
    "src/links/registry.rs",
    "src/main.rs",
    "src/ownership.rs",
    "src/paths.rs",
    "src/process.rs",
    "src/python.rs",
    "src/python_errors.rs",
    "src/red_green/mod.rs",
    "src/red_green/tree.rs",
    "src/rust_text.rs",
    "src/stream.rs",
    "src/temp_dir.rs",
    "src/text.rs",
    "src/tools/chaos_judge_figure.rs",
    "src/tools/chaos_judge_invariant.rs",
    "src/tools/chaos_judge_ordering_validity.rs",
    "src/tools/chaos_judge_reach.rs",
    "src/tools/chaos_judge_reach_validity.rs",
    "src/tools/chaos_judge_validity.rs",
    "src/tools/chaos_reach_probe.rs",
    "src/tools/chaos_receipt_replay.rs",
    "src/tools/chaos_run_scenario.rs",
    "src/tools/chaos_validate_contract.rs",
    "src/tools/mod.rs",
];

/// The package's directory below the repository's top level; `ABOVE` leads from it to that top.
const PLACE: &str = "crates/kestrike-tools";
const ABOVE: &str = "../../";

/// The build inputs above the package's directory that each judge of `CHAOS_JUDGES` hashes. Each
/// entry is `ABOVE` and the path of a regular file below the repository's top, and satisfies the checks
/// of `input_file`: Cargo's configuration file, the workflow whose `STABLE` line `scripts/tool.sh`
/// reads for the toolchain it builds with, the lock file, the workspace's manifest and that launcher.
/// A digest holds the workflow as that line and the lock file as the closure of the tools package;
/// `projection::Input::of` names the two.
const CHAOS_INPUTS: &[&str] = &[
    "../../.cargo/config.toml",
    "../../.github/workflows/agent-checks.yml",
    "../../Cargo.lock",
    "../../Cargo.toml",
    "../../scripts/tool.sh",
];

/// Cargo reads `.cargo/config` in place of `.cargo/config.toml` where both stand, so the build stops
/// at an entry of any kind at this path. The entry is `ABOVE` and a path below the repository's top.
const CHAOS_ABSENT: &[&str] = &["../../.cargo/config"];

fn test_named(name: &[u8]) -> bool {
    [b"_tests.rs".as_slice(), b"_support.rs", b"_recorded.json"]
        .iter()
        .any(|ending| name.ends_with(ending))
        || (name.starts_with(b"recorded") && name.ends_with(b".json"))
}

fn judges(package: &Path) -> Result<String, String> {
    let mut met = Vec::new();
    // These paths are relative to the repository root. The source directory includes files
    // added or removed between the hook build and the pushed tip.
    let mut inputs = std::collections::BTreeSet::from(
        [
            "crates/kestrike-tools/src/",
            "crates/kestrike-tools/Cargo.toml",
            "crates/kestrike-tools/build.rs",
            "Cargo.toml",
            "Cargo.lock",
            "build.rs",
            ".cargo/",
            "rust-toolchain",
            "rust-toolchain.toml",
            ".github/workflows/agent-checks.yml",
            "scripts/tool.sh",
        ]
        .map(str::to_owned),
    );
    let mut text = format!(
        "const JUDGES: [(&str, &str, &[&str]); {}] = [\n",
        JUDGES.len()
    );
    for judge in JUDGES {
        let own = format!("src/{judge}");
        let chaos = CHAOS_JUDGES.contains(&judge);
        let mut directories = vec![own.as_str()];
        if chaos {
            directories.extend(CHAOS_DIRECTORIES.iter().filter(|shared| **shared != own));
        }
        let mut found = Vec::new();
        for directory in ["src"].into_iter().chain(directories.iter().copied()) {
            let at = package.join(directory);
            match fs::symlink_metadata(&at) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => {
                    return Err(format!(
                        "{}: src and a judge's directory are directories, and this is a link or \
                         another entry",
                        at.display()
                    ));
                }
                Err(error) => return Err(format!("{}: {error}", at.display())),
            }
            if directory != "src" {
                walk(package, Path::new(directory), &mut found)?;
            }
        }
        let mut hashed = Vec::new();
        for path in found {
            let shown = path.display();
            let named = path.to_str();
            met.extend(named.map(str::to_owned));
            let on = |list: &[&str]| named.is_some_and(|named| list.contains(&named));
            let (test_only, production) = (on(TEST_ONLY), on(PRODUCTION));
            let name = path.file_name().unwrap_or_default().as_encoded_bytes();
            let by_name = (name.ends_with(b".rs") || name.ends_with(b".json")) && !test_named(name);
            if test_only && !by_name {
                return Err(format!(
                    "{shown}: TEST_ONLY names a file the name rule leaves out"
                ));
            }
            if production && by_name {
                return Err(format!(
                    "{shown}: PRODUCTION names a file the name rule hashes"
                ));
            }
            if !(production || (by_name && !test_only)) {
                continue;
            }
            match named {
                Some(named) if !named.contains(['\\', '\n', '\r']) && named.trim_end() == named => {
                    hashed.push(named.to_owned())
                }
                _ => {
                    return Err(format!(
                        "{path:?}: a hashed path is UTF-8 and holds no backslash or line feed, which \
                         sha256sum escapes, no carriage return, which splits the line a reader compares, \
                         and no trailing whitespace, which Cargo trims from a watched path; rename it"
                    ));
                }
            }
        }
        if !hashed
            .iter()
            .any(|path| path.starts_with(&format!("{own}/")))
        {
            return Err(format!(
                "src/{judge}: the judge's directory holds no hashed file"
            ));
        }
        if chaos {
            for file in CHAOS_FILES {
                shared_file(package, file)?;
                hashed.push((*file).to_owned());
            }
            let top = checked_top(package)?;
            for input in CHAOS_INPUTS {
                input_file(&top, input)?;
                hashed.push((*input).to_owned());
            }
            for path in CHAOS_ABSENT {
                absent_entry(&top, path)?;
            }
        }
        hashed.sort_unstable();
        let mut lines = String::new();
        for path in &hashed {
            inputs.insert(match path.strip_prefix("../../") {
                Some(above) => above.to_owned(),
                None => format!("crates/kestrike-tools/{path}"),
            });
            let absolute = package.join(path);
            println!("cargo::rerun-if-changed={}", absolute.display());
            let failed = |error: io::Error| format!("{}: {error}", absolute.display());
            let mut file = fs::File::open(&absolute).map_err(failed)?;
            if !file.metadata().map_err(failed)?.is_file() {
                return Err(format!(
                    "{}: the hashed file is no regular file",
                    absolute.display()
                ));
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(failed)?;
            let digest: [u8; 32] = match projection::Input::of(path) {
                None => Sha256::digest(&bytes).into(),
                Some(input) => input.sha256(&bytes).map_err(|refused| {
                    let line = match refused.line() {
                        0 => String::new(),
                        line => format!("line {line}: "),
                    };
                    format!("{}: {line}{}", absolute.display(), refused.reason())
                })?,
            };
            lines.push_str(&format!("{}  {path}\n", hex(&digest)));
        }
        text.push_str(&format!(
            "    ({judge:?}, {:?}, &{hashed:?}),\n",
            hex(&Sha256::digest(lines.as_bytes()))
        ));
    }
    for (list, entries) in [("TEST_ONLY", TEST_ONLY), ("PRODUCTION", PRODUCTION)] {
        if let Some(entry) = entries
            .iter()
            .find(|entry| !met.iter().any(|path| path == *entry))
        {
            return Err(format!(
                "{entry}: {list} names no regular file of a judge's directory"
            ));
        }
    }
    text.push_str(&format!(
        "];\nconst TEST_ONLY_PATHS: &[&str] = &{TEST_ONLY:?};\nconst PRODUCTION_PATHS: &[&str] = \
         &{PRODUCTION:?};\nconst SHARING_JUDGES: &[&str] = &{CHAOS_JUDGES:?};\nconst SHARED_DIRECTORIES: \
         &[&str] = &{CHAOS_DIRECTORIES:?};\nconst SHARED_FILES: &[&str] = &{CHAOS_FILES:?};\nconst \
         SHARED_INPUTS: &[&str] = &{CHAOS_INPUTS:?};\nconst SHARED_ABSENT: &[&str] = \
         &{CHAOS_ABSENT:?};\n"
    ));
    let inputs: Vec<_> = inputs.into_iter().collect();
    text.push_str(&format!(
        "pub(crate) const TOOL_BUILD_INPUTS: &[&str] = &{inputs:?};\n"
    ));
    Ok(text)
}

/// `spelled` reads `path` as written: each part between slashes is a name other than `.` and `..`, so
/// a path has one spelling, the one a Git listing and `frozen_paths` give it.
fn spelled(path: &str) -> bool {
    !path.contains(['\\', '\n', '\r'])
        && path.trim_end() == path
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// `shared_file` passes a path of `CHAOS_FILES` that stands as a regular file under directories of the
/// package, outside `CHAOS_DIRECTORIES`. It rejects a path that `spelled` refuses: a part between
/// slashes that is empty, `.` or `..`, a backslash, a line feed, a carriage return or trailing
/// whitespace.
fn shared_file(package: &Path, file: &str) -> Result<(), String> {
    if !spelled(file)
        || CHAOS_DIRECTORIES
            .iter()
            .any(|directory| Path::new(file).starts_with(directory))
    {
        return Err(format!(
            "{file}: CHAOS_FILES names a path of names joined by single slashes outside \
             CHAOS_DIRECTORIES, with no backslash, line feed, carriage return or trailing whitespace"
        ));
    }
    regular_below(package, file, "CHAOS_FILES")
}

/// `checked_top` gives the repository's top, the directory two levels above the package. It requires
/// the package to stand at `PLACE` below the top with a directory at each of the two components, so
/// `ABOVE` leads from the package's directory to the top through no link.
fn checked_top(package: &Path) -> Result<PathBuf, String> {
    let top = package
        .parent()
        .and_then(Path::parent)
        .filter(|top| top.join(PLACE) == package);
    let Some(top) = top else {
        return Err(format!(
            "{}: the package stands at {PLACE} below the repository's top, where the files of \
             CHAOS_INPUTS are hashed",
            package.display()
        ));
    };
    let mut at = top.to_owned();
    for part in Path::new(PLACE).components() {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "{}: a directory above the package is a link or another entry, so {ABOVE} names \
                     no repository's top",
                    at.display()
                ));
            }
            Err(error) => return Err(format!("{}: {error}", at.display())),
        }
    }
    Ok(top.to_owned())
}

fn outside<'a>(path: &'a str, list: &str) -> Result<&'a str, String> {
    path.strip_prefix(ABOVE)
        .filter(|below| spelled(below) && !Path::new(below).starts_with(PLACE))
        .ok_or_else(|| {
            format!(
                "{path}: {list} names {ABOVE} and a path of names joined by single slashes outside \
                 {PLACE}, with no backslash, line feed, carriage return or trailing whitespace"
            )
        })
}

/// `input_file` accepts a `CHAOS_INPUTS` path when `outside` accepts the full path and the suffix it
/// returns stands as a regular file under directories of `top`, the repository's top.
fn input_file(top: &Path, input: &str) -> Result<(), String> {
    regular_below(top, outside(input, "CHAOS_INPUTS")?, "CHAOS_INPUTS")
}

/// `absent_entry` accepts a `CHAOS_ABSENT` path when `outside` accepts the full path and returns a
/// suffix at which `top` holds no entry, a link included. It watches the directory above that path, so
/// a build after an entry appears there runs the script again.
fn absent_entry(top: &Path, path: &str) -> Result<(), String> {
    let at = top.join(outside(path, "CHAOS_ABSENT")?);
    if let Some(above) = at.parent() {
        println!("cargo::rerun-if-changed={}", above.display());
    }
    match fs::symlink_metadata(&at) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{}: {error}", at.display())),
        Ok(_) => Err(format!(
            "{}: Cargo reads this entry in place of a file the chaos judges hash; remove it",
            at.display()
        )),
    }
}

/// `regular_below` passes where `relative`, a path that `spelled` passes, names a regular file of
/// `base` with a directory at each component above it. `list` names the list in a refusal.
fn regular_below(base: &Path, relative: &str, list: &str) -> Result<(), String> {
    let mut at = base.to_owned();
    let mut parts = Path::new(relative).components().peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        let last = parts.peek().is_none();
        match fs::symlink_metadata(&at) {
            Ok(metadata) if last && metadata.is_file() => {}
            Ok(metadata) if !last && metadata.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "{}: a file of {list} is a regular file under directories, and this is a link \
                     or another entry",
                    at.display()
                ));
            }
            Err(error) => return Err(format!("{}: {error}", at.display())),
        }
    }
    Ok(())
}

/// `walk` pushes onto `files` the path under `package` of each regular file of `directory` at every
/// depth, listing each directory in ascending order of its names' bytes and passing over names that
/// begin with `.`.
fn walk(package: &Path, directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let absolute = package.join(directory);
    let failed = |error: io::Error| format!("{}: {error}", absolute.display());
    let mut names = Vec::new();
    for entry in fs::read_dir(&absolute).map_err(failed)? {
        names.push(entry.map_err(failed)?.file_name());
    }
    names.sort_unstable();
    for name in names {
        if name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = directory.join(&name);
        let at = package.join(&path);
        let kind = match fs::symlink_metadata(&at) {
            Ok(metadata) => metadata.file_type(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("{}: {error}", at.display())),
        };
        if kind.is_dir() {
            walk(package, &path, files)?;
        } else if kind.is_file() {
            files.push(path);
        } else {
            return Err(format!(
                "{}: the entry of a judge's directory is neither a regular file nor a directory",
                at.display()
            ));
        }
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The strict and reserved keywords of edition 2024 that match `[a-z][a-z0-9_]*`; `list` refuses each as
/// a module name.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// `list` returns the modules of `directory`, other than the entry `skip`, in ascending order of their
/// entry names' bytes. `list` skips dot-prefixed names and keeps as candidates a directory, a link to one
/// and an entry matching `*.rs`; `list` classifies candidates in entry-name byte order and returns an
/// error with the path and the reason of the first that is invalid. `taken` holds the module names that
/// the including file reserves.
fn list(directory: &Path, skip: &str, taken: &[&str]) -> Result<Vec<Module>, String> {
    let prefix = directory
        .to_str()
        .expect("the directory joins UTF-8 names to CARGO_MANIFEST_DIR, which reads as UTF-8");
    let mut names = Vec::new();
    for entry in fs::read_dir(directory).map_err(|error| format!("{prefix}: {error}"))? {
        let name = entry
            .map_err(|error| format!("{prefix}: {error}"))?
            .file_name();
        if name != skip {
            names.push(name);
        }
    }
    names.sort_unstable();
    let mut modules: Vec<Module> = Vec::new();
    for name in names {
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b".") {
            continue;
        }
        let path = directory.join(&name);
        let kind = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata.file_type(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("{}: {error}", path.display())),
        };
        let linked_directory = kind.is_symlink()
            && !bytes.ends_with(b".rs")
            && match fs::metadata(&path) {
                Ok(to) => to.is_dir(),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    false
                }
                Err(error) => return Err(format!("{}: {error}", path.display())),
            };
        if !(bytes.ends_with(b".rs") || kind.is_dir() || linked_directory) {
            continue;
        }
        let refuse = |reason: &str| {
            format!(
                "{}: {reason}; a directory, a link to one or a `*.rs` entry of {prefix} is a regular file <id>.rs \
                 or a directory <id>/ that holds a regular file mod.rs, with <id> matching [a-z][a-z0-9_]*",
                path.display()
            )
        };
        let Ok(name) = name.into_string() else {
            return Err(refuse("the name is not UTF-8"));
        };
        let (id, root) = if kind.is_symlink() {
            return Err(refuse("a link"));
        } else if kind.is_dir() {
            let root = format!("{prefix}/{name}/mod.rs");
            match fs::symlink_metadata(&root) {
                Ok(metadata) if metadata.is_file() => (name.clone(), root),
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(format!("{root}: {error}"));
                }
                _ => return Err(refuse("a directory that holds no regular file mod.rs")),
            }
        } else if kind.is_file() {
            match name.strip_suffix(".rs") {
                Some(id) => (id.to_owned(), format!("{prefix}/{name}")),
                None => {
                    unreachable!("a regular file reaches this point only with a name ending in .rs")
                }
            }
        } else {
            return Err(refuse("neither a regular file nor a directory"));
        };
        if !is_module_name(&id) {
            return Err(refuse("the module name is outside [a-z][a-z0-9_]*"));
        }
        if KEYWORDS.contains(&id.as_str()) || taken.contains(&id.as_str()) {
            return Err(refuse(&format!(
                "the module name is a Rust keyword or one of {taken:?}, which the build reserves"
            )));
        }
        // Among valid entry names, `<id>` and `<id>.rs` sort consecutively because `.` sorts before every
        // valid identifier byte.
        if modules.last().is_some_and(|last| last.id == id) {
            return Err(refuse(&format!(
                "a file beside the directory {id}/ of the same module"
            )));
        }
        modules.push(Module {
            entry: name,
            id,
            root,
        });
    }
    Ok(modules)
}

/// `is_module_name` holds when `id` matches `[a-z][a-z0-9_]*`.
fn is_module_name(id: &str) -> bool {
    let mut bytes = id.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn variable(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|error| format!("{name}: {error}"))
}

/// `write` writes `text` to a new file beside `path`, under the first free name of `.NAME.PID-N`, and
/// renames it over `path`, so an entry at `path` that is no regular file, a link included, is replaced or
/// refused and never written through.
fn write(path: &Path, text: &str) -> Result<(), String> {
    let failed = |at: &Path, error: std::io::Error| format!("{}: {error}", at.display());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let parent = path.parent().unwrap_or(Path::new("."));
    for at in 0usize.. {
        let staged = parent.join(format!(".{name}.{}-{at}", std::process::id()));
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(failed(&staged, error)),
        };
        let written = std::io::Write::write_all(&mut file, text.as_bytes())
            .map_err(|error| failed(&staged, error))
            .and_then(|()| fs::rename(&staged, path).map_err(|error| failed(path, error)));
        if written.is_err() {
            let _ = fs::remove_file(&staged);
        }
        return written;
    }
    unreachable!("an unbounded range yields a name")
}
