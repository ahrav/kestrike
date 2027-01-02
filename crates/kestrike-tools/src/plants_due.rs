//! [`run`] prints which plants of `verification/plants/` a change from a base to `HEAD` makes due,
//! and the command of the plant lane that runs them. A plant is due where the change touches its
//! directory, a file its record names, its proof's file or its test target's root, or moves its
//! proof to another file. The proof's file is the first file the module walk of
//! [`crate::verify_receipts::ModuleWalk`] reaches for the proof's module path, from its record's
//! test target's root or else from the library's and the binary's roots.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::json::{self, Value};
use crate::temp_dir::make_temp_dir;
use crate::text::{Text, text};
use crate::verify_receipts::{Fault, ModuleWalk};

mod base_tree;

pub(crate) use base_tree::file_at;

const STORE: &str = "verification/plants";
const LIBRARY: &str = "crates/kestrike";
const NOT_DUE: &str = "changes no plant, no file a plant names, no file of the runner or its self-tests, and not Cargo.lock";

struct Plant {
    /// The directory's name, decoded by [`Text::from_os`].
    name: Text,
    files: Vec<Value>,
    proof: Text,
    target: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    /// The proof's file as a path relative to the tree, decoded by [`Text::from_os`].
    file: Option<Text>,
    root: Value,
    sound: Value,
}

/// `git` returns the standard output of `git args` started in `top` with the null device as its
/// standard input and `GIT_NO_REPLACE_OBJECTS=1` in its environment, as the blob batch of
/// `base_tree` runs, so the diff, the merge base, the listing and the blobs come from the objects
/// the ids name. `GIT_GRAFT_FILE` is empty, a path that names no file, so the merge base and the
/// diff follow each commit's stored parents in a checkout that holds a graft file.
///
/// # Errors
///
/// `git` returns the command with the start error when Git cannot start, and the command with its
/// exit status and its standard error when Git exits other than 0.
fn git(top: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let environ = crate::kani::top::bounded(top, &std::env::vars_os().collect())?;
    let output = Command::new("git")
        .current_dir(top)
        .args(args)
        .env_clear()
        .envs(environ)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("git {} cannot start: {error}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} ended with {}: {}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim_end()
        ));
    }
    Ok(output.stdout)
}

/// `store` returns the plants of the directories of `verification/plants/`, a name outside UTF-8
/// included. Each directory must contain a `plant.json` that reads as a JSON object with a list
/// `files` and a text `proof`, a lone surrogate in it included, and the plants stand in the
/// order of the directories' names as [`Text::from_os`] decodes them. `store` skips unreadable records. `store` returns an empty list if the
/// store path is missing, is not a directory, or yields `EACCES` or `EPERM` during listing.
///
/// # Errors
///
/// `store` also returns an empty list when `read_dir` fails with `ELOOP` or `EBADF`. For all
/// remaining listing errors, `store` returns `Err` with the store path and error message.
fn store(top: &Path) -> Result<Vec<Plant>, String> {
    let listed = top.join(STORE);
    let failed = |error: io::Error| format!("{}: {error}", listed.display());
    let empty = |error: &io::Error| {
        matches!(
            error.kind(),
            io::ErrorKind::NotFound
                | io::ErrorKind::NotADirectory
                | io::ErrorKind::PermissionDenied
        ) || matches!(error.raw_os_error(), Some(libc::ELOOP | libc::EBADF))
    };
    let listing = match fs::read_dir(&listed) {
        Ok(listing) => listing,
        Err(error) if empty(&error) => return Ok(Vec::new()),
        Err(error) => return Err(failed(error)),
    };
    let mut names = Vec::new();
    for entry in listing {
        match entry {
            Ok(entry) => names.push((Text::from_os(&entry.file_name()), entry.file_name())),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(Vec::new()),
            Err(error) => return Err(failed(error)),
        }
    }
    names.sort();
    let mut plants = Vec::new();
    for (name, directory) in names {
        let read = fs::read(top.join(STORE).join(directory).join("plant.json"));
        let Some(Value::Object(record)) = read
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| json::parse(&text).ok())
        else {
            continue;
        };
        if let (Some(Value::Array(files)), Some(Value::String(proof))) =
            (record.get("files"), record.get("proof"))
        {
            plants.push(Plant {
                name,
                files: files.clone(),
                proof: proof.clone(),
                target: record
                    .get("target")
                    .filter(|target| **target != Value::Null)
                    .cloned(),
            });
        }
    }
    Ok(plants)
}

/// `named` returns each test target of the library in `tree` as Cargo names it, the object
/// `bash <top>/scripts/tool.sh plant-runner roots --cargo=<cargo> <tree> crates/kestrike`
/// prints, started in the checkout `top`: each
/// target's name with its root and whether the walk starts there. The command reads the null
/// device and writes its diagnostics to this process's standard error. `named` returns
/// `Ok(None)`, no answer, where the command exits other than 0 and where it prints JSON `null`.
///
/// # Errors
///
/// `named` returns an error where the command cannot start or its output on exit 0 is no UTF-8
/// JSON value.
fn named(top: &Path, tree: &Path, cargo: &str) -> Result<Option<Value>, String> {
    let run = Command::new("bash")
        .arg(top.join("scripts/tool.sh"))
        .args(["plant-runner", "roots"])
        .current_dir(top)
        .arg(format!("--cargo={cargo}"))
        .arg(tree)
        .arg(LIBRARY)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| format!("plant-runner roots cannot start: {error}"))?;
    if !run.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8(run.stdout)
        .map_err(|error| format!("plant-runner roots printed no UTF-8: {error}"))?;
    json::parse(&text)
        .map(|reply| Some(reply).filter(|reply| *reply != Value::Null))
        .map_err(|error| format!("plant-runner roots printed no JSON value: {error}"))
}

/// `rooted` holds where `pair` is a target's row of a roots reply: a root that is a relative path
/// as text in the form Git lists a path, each component between `/` a plain name as
/// [`crate::paths::single`] judges it, followed by a JSON boolean. [`due`] compares the root's
/// bytes with each changed path.
fn rooted(pair: &[Value]) -> bool {
    let [Value::String(root), Value::Bool(_)] = pair else {
        return false;
    };
    root.to_os().is_some_and(|path| {
        let mut parts = path.as_bytes().split(|&byte| byte == b'/');
        parts.all(|part| crate::paths::single(OsStr::from_bytes(part)))
    })
}

/// `place` returns where `plant`'s proof stands in `tree`: the root `roots` names for its
/// target and whether the walk starts there, and the first file the module walk reaches for
/// the proof's module path, from that root where the walk starts there and else from the
/// library's and the binary's roots. A plant with a text target that `roots` lacks has no root
/// and a start flag of `false` (`null` when `roots` is `None`); in both cases the walk tries the
/// existing `src/lib.rs` and `src/main.rs`, in that order. A file on the walk that cannot be read
/// leaves the proof's file unknown.
///
/// # Errors
///
/// `place` returns an error message when the walk reports a fault other than `Unreadable`, when
/// the reached file's path lacks the `tree` prefix, when the selected target's entry in
/// `roots` is anything other than a row [`rooted`] takes, or, for a plant with a text target, when
/// `roots` is a truthy value other than an object.
fn place(plant: &Plant, tree: &Path, roots: Option<&Value>) -> Result<Place, String> {
    let (root, sound) = match &plant.target {
        Some(Value::String(target)) => {
            let held = match roots {
                Some(Value::Object(roots)) => roots.get_text(target).cloned(),
                Some(other) if crate::python::truthy(other) => {
                    return Err(format!(
                        "plant-runner roots gave {}, no object of targets",
                        json::line(other)
                    ));
                }
                _ => None,
            };
            match held {
                Some(Value::Array(pair)) if rooted(&pair) => (pair[0].clone(), pair[1].clone()),
                Some(other) => {
                    return Err(format!(
                        "plant-runner roots gave {} for a target",
                        json::line(&other)
                    ));
                }
                None if roots.is_none() => (Value::Null, Value::Null),
                None => (Value::Null, Value::Bool(false)),
            }
        }
        _ => (Value::Null, Value::Bool(false)),
    };
    let library = tree.join(LIBRARY);
    let starts = crate::python::truthy(&sound);
    let sources: Vec<PathBuf> = match &root {
        Value::String(root) if starts => root
            .to_os()
            .map(|root| tree.join(root))
            .into_iter()
            .collect(),
        _ => ["src/lib.rs", "src/main.rs"]
            .iter()
            .map(|name| library.join(name))
            .filter(|path| path.is_file())
            .collect(),
    };
    // `known` is the proof's text ahead of its first lone surrogate. A module's name that holds
    // one, a name with `::` behind it, is declared in no file, so the walk follows the names
    // ahead of it and reaches no file.
    let codes: Vec<u32> = plant.proof.code_points().collect();
    let known: String = codes
        .iter()
        .map_while(|&code| char::from_u32(code))
        .collect();
    let behind = &codes[known.chars().count()..];
    let declared = !behind.windows(2).any(|pair| pair == [0x3a, 0x3a]);
    let mut names: Vec<&str> = known.split("::").collect();
    names.pop();
    let walk = ModuleWalk::new(if starts { tree } else { &library });
    let mut file = None;
    for source in sources {
        match walk.module_walk(&source, &names, true) {
            Ok(Some(walked)) if declared => {
                let relative = walked.file().strip_prefix(tree).map_err(|_| {
                    format!(
                        "{} is not under {}",
                        walked.file().display(),
                        tree.display()
                    )
                })?;
                file = Some(Text::from_os(relative.as_os_str()));
                break;
            }
            Ok(_) => {}
            Err(fault) if fault.class() == "Unreadable" => break,
            Err(fault) => return Err(walked_fault(&fault)),
        }
    }
    Ok(Place { file, root, sound })
}

fn walked_fault(fault: &Fault) -> String {
    format!("the module walk ended: {fault}")
}

fn moved(plant: &Plant, was: &Place, now: &Place) -> Option<Text> {
    let target = plant.target.as_ref()?;
    if !(crate::python::truthy(&was.sound) && crate::python::truthy(&now.sound)) {
        return Some(text!(
            "Cargo names no root file for the test target ",
            json::line(target)
        ));
    }
    moved_file(Some(target), was, now)
}

/// `moved_file` returns a reason naming the proof's file in the merge base and in the checkout when
/// the two `file` values differ, or when `target` is `Some` and the checkout's `file` is `None`.
fn moved_file(target: Option<&Value>, was: &Place, now: &Place) -> Option<Text> {
    if was.file != now.file || (target.is_some() && now.file.is_none()) {
        let shown = |file: &Option<Text>| file.clone().unwrap_or_else(|| "none".into());
        return Some(text!(
            "the proof's file was ",
            shown(&was.file),
            " and is ",
            shown(&now.file)
        ));
    }
    None
}

/// `due` returns the lines [`run`] prints for the change from the merge base of `base` and `HEAD`
/// to `HEAD` in the checkout at `top`. A changed path matching a `store_wide` entry (prefix match
/// for entries ending in `/`, exact match otherwise) makes the whole store due. `due` compares the
/// bytes of each changed path with listed files, proof files and target roots. When a path under
/// `verification/plants/` has at least four components and matches no `store_wide` entry, `due`
/// matches the third component's bytes against plant names in store order, stopping at the first
/// match.
///
/// # Errors
///
/// `due` returns the error of a Git command it needs, of the base tree's extraction and of a
/// proof's walk. It returns an error for a changed path outside UTF-8 that makes the store or a
/// plant due, for a printed reason that names a proof's file outside UTF-8, and for a due plant
/// whose name is outside UTF-8.
fn due(top: &Path, base: &str, cargo: &str, store_wide: &[String]) -> Result<Vec<String>, String> {
    let resolved = top
        .canonicalize()
        .map_err(|error| format!("{}: {error}", top.display()))?;
    let top = resolved.as_path();
    let range = format!("{base}...HEAD");
    let listed = git(top, &["diff", "--name-only", "--no-renames", "-z", &range])?;
    let mut changed: Vec<&[u8]> = listed.split(|&byte| byte == 0).collect();
    changed.pop();
    let store = store(top)?;
    let roots = named(top, top, cargo)?;
    let mut proofs: Vec<Vec<Place>> = Vec::new();
    for plant in &store {
        proofs.push(vec![place(plant, top, roots.as_ref())?]);
    }
    let mut shifted: Vec<(usize, Text)> = Vec::new();
    let library = format!("{LIBRARY}/");
    if changed
        .iter()
        .any(|path| path.starts_with(library.as_bytes()))
    {
        let held = git(top, &["merge-base", base, "HEAD"])?;
        let held = String::from_utf8_lossy(&held).trim().to_owned();
        let before =
            make_temp_dir("tmp", &std::env::temp_dir()).map_err(|error| error.to_string())?;
        let judged = (|| {
            base_tree::materialize(top, &held, &before)?;
            let tree = before
                .canonicalize()
                .map_err(|error| format!("{}: {error}", before.display()))?;
            let base_roots = named(top, &tree, cargo)?;
            for (at, plant) in store.iter().enumerate() {
                let was = place(plant, &tree, base_roots.as_ref())?;
                let now = &proofs[at][0];
                let reason = match &plant.target {
                    Some(_) => moved(plant, &was, now),
                    None => moved_file(None, &was, now),
                };
                if let Some(reason) = reason {
                    shifted.push((at, reason));
                }
                proofs[at].push(was);
            }
            Ok::<(), String>(())
        })();
        let _ = fs::remove_dir_all(&before);
        judged?;
    }
    let mut whole: Vec<&str> = Vec::new();
    let mut due: Vec<Vec<String>> = vec![Vec::new(); store.len()];
    let mut named = vec![false; store.len()];
    let index = |name: &[u8]| {
        let name = Text::from_os(OsStr::from_bytes(name));
        store.iter().position(|plant| plant.name == name)
    };
    let manifest = format!("{LIBRARY}/Cargo.toml");
    for &bytes in &changed {
        let real = OsStr::from_bytes(bytes);
        let path = Text::from_os(real);
        let (root, split) = crate::paths::parts_os(bytes);
        let in_store = root.is_empty() && split.starts_with(&[&b"verification"[..], b"plants"]);
        let wide = store_wide.iter().any(|name| {
            if name.ends_with('/') {
                bytes.starts_with(name.as_bytes())
            } else {
                bytes == name.as_bytes()
            }
        });
        // `entire` marks a store-wide change. `reached` stores plant indices; the directory match
        // and the per-plant check can each add the same index.
        let (mut entire, mut reached) = (false, Vec::new());
        if wide || (in_store && split.len() < 4) {
            entire = true;
        } else if let Some(at) = in_store.then(|| index(split[2])).flatten() {
            reached.push(at);
        } else if in_store {
            let plant = top.join(STORE).join(OsStr::from_bytes(split[2]));
            entire = top.join(real).exists() || plant.is_dir();
        }
        for (at, plant) in store.iter().enumerate() {
            let named_file = plant
                .files
                .iter()
                .any(|file| matches!(file, Value::String(file) if *file == path));
            let proof = proofs[at].iter().any(|found| {
                found.file.as_ref() == Some(&path)
                    || matches!(&found.root, Value::String(root) if *root == path)
            });
            let targeted = plant.target.is_some()
                && (bytes == manifest.as_bytes() || proofs[at][0].sound == Value::Null);
            if named_file || proof || targeted {
                reached.push(at);
            }
        }
        if !entire && reached.is_empty() {
            continue;
        }
        let Ok(shown) = std::str::from_utf8(bytes) else {
            return Err(format!(
                "the changed path {} is no UTF-8 and stands in a line to print",
                path.repr()
            ));
        };
        if entire {
            whole.push(shown);
        }
        for at in reached {
            due[at].push(shown.to_owned());
            named[at] = true;
        }
    }
    for (at, reason) in shifted {
        if !named[at] {
            let Some(shown) = reason.to_str() else {
                return Err(format!(
                    "the reason {} names a path that is no UTF-8 and stands in a line to print",
                    reason.repr()
                ));
            };
            due[at].push(shown.to_owned());
            named[at] = true;
        }
    }
    let mut lines: Vec<String> = whole
        .iter()
        .map(|path| format!("due, the whole store: {path}"))
        .collect();
    let mut listed: Vec<(&str, &Vec<String>)> = Vec::new();
    for ((plant, due), _) in store.iter().zip(&due).zip(&named).filter(|row| *row.1) {
        let Some(name) = plant.name.to_str() else {
            return Err(format!(
                "the plant's name {} is no UTF-8 and stands in a line to print",
                plant.name.repr()
            ));
        };
        listed.push((name, due));
    }
    listed.sort_by(|left, right| left.0.cmp(right.0));
    for (name, paths) in &listed {
        lines.push(format!("due, plant {name}: {}", paths.join(", ")));
    }
    if !whole.is_empty() {
        lines.push("run: bash scripts/rust-lane.sh plants".into());
    } else if !listed.is_empty() {
        let names: Vec<Text> = listed.iter().map(|(name, _)| Text::from(*name)).collect();
        lines.push(format!(
            "run: bash scripts/rust-lane.sh plants {}",
            crate::shell::join(&names)
        ));
    } else {
        lines.push(format!("not due: {base}...HEAD {NOT_DUE}"));
    }
    Ok(lines)
}

/// `run` takes the base, the path of the Cargo that names the test targets' roots (empty for
/// none), and then the paths whose change makes the whole store due, and prints
/// each line of [`due`] on standard output with exit 0. It writes `plants-due: <reason>` on
/// standard error and returns 1 on a [`due`] error. It returns 120 if writing the result or the
/// error, or flushing standard output, fails.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let words: Option<Vec<String>> = args
        .iter()
        .map(|arg| arg.to_str().map(str::to_owned))
        .collect();
    let Some([base, cargo, store_wide @ ..]) = words.as_deref() else {
        let _ = writeln!(
            io::stderr(),
            "plants-due: usage: plants-due BASE CARGO [STORE-WIDE ...]"
        );
        return 2;
    };
    let base = if base.is_empty() {
        "origin/main"
    } else {
        base.as_str()
    };
    match due(top, base, cargo, store_wide) {
        Ok(lines) => {
            let mut out = io::stdout().lock();
            let written = lines
                .iter()
                .try_for_each(|line| writeln!(out, "{line}"))
                .and_then(|()| out.flush());
            if written.is_ok() { 0 } else { 120 }
        }
        Err(reason) => {
            let written = writeln!(io::stderr(), "plants-due: {reason}");
            if written.is_ok() { 1 } else { 120 }
        }
    }
}
