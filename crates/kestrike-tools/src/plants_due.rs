//! [`run`] prints which plants of `verification/plants/` a change from a base to `HEAD` makes due,
//! and the command of the plant lane that runs them. A plant is due where the change touches its
//! directory, a file its record names, its proof's file or its test target's root, or moves its
//! proof to another file. The proof's file is the first file the module walk of
//! [`crate::verify_receipts::ModuleWalk`] reaches for the proof's module path, from its record's
//! test target's root or else from the library's and the binary's roots.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::json::{self, Value};
use crate::temp_dir::make_temp_dir;
use crate::text::Text;
use crate::verify_receipts::{Fault, ModuleWalk};

const STORE: &str = "verification/plants";
const LIBRARY: &str = "crates/kestrike";
const NOT_DUE: &str = "changes no plant, no file a plant names, no file of the runner or its self-tests, and not Cargo.lock";

struct Plant {
    name: String,
    files: Vec<Value>,
    proof: String,
    target: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    file: Option<String>,
    root: Value,
    sound: Value,
}

fn git(top: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .current_dir(top)
        .args(args)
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

/// `store` returns plants from `verification/plants/` directories whose names are valid UTF-8.
/// Each directory must contain a `plant.json` that reads as
/// a JSON object with a list `files` and a text `proof`, and the plants stand in the order of the
/// directories' names. `store` skips unreadable records. `store` returns an empty list if the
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
            Ok(entry) => names.extend(entry.file_name().into_string().ok()),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(Vec::new()),
            Err(error) => return Err(failed(error)),
        }
    }
    names.sort();
    let mut plants = Vec::new();
    for name in names {
        let read = fs::read(top.join(STORE).join(&name).join("plant.json"));
        let Some(Value::Object(record)) = read
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| json::parse(&text).ok())
        else {
            continue;
        };
        if let (Some(Value::Array(files)), Some(Value::String(proof))) =
            (record.get("files"), record.get("proof"))
            && let Some(proof) = proof.to_str()
        {
            plants.push(Plant {
                name,
                files: files.clone(),
                proof: proof.to_owned(),
                target: record
                    .get("target")
                    .filter(|target| **target != Value::Null)
                    .cloned(),
            });
        }
    }
    Ok(plants)
}

/// `normpath` is `os.path.normpath` of a POSIX path: `.` parts and repeated separators leave. A
/// `..` component cancels a preceding ordinary component. Relative paths retain unmatched `..`
/// components; absolute paths stop at the root. Exactly two leading slashes remain two.
fn normpath(path: &str) -> String {
    let leading = match path.bytes().take_while(|&byte| byte == b'/').count() {
        0 => "",
        2 => "//",
        _ => "/",
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if !leading.is_empty() && parts.is_empty() => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let joined = format!("{leading}{}", parts.join("/"));
    if joined.is_empty() {
        ".".into()
    } else {
        joined
    }
}

/// `named` returns each test target of the library in `tree` as Cargo names it, the object
/// `bash <top>/scripts/tool.sh plant-runner roots --cargo=<cargo> <tree> crates/kestrike`
/// prints, started in the checkout `top`: each
/// target's name with its root and whether the walk starts there. The command reads the null
/// device and writes its diagnostics to this process's standard error. `named` returns
/// `Ok(None)` where the command exits other than 0.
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
        .map(Some)
        .map_err(|error| format!("plant-runner roots printed no JSON value: {error}"))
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
/// `roots` is anything other than a two-element array, or, for a plant with a text target, when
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
                Some(Value::Array(pair)) if pair.len() == 2 => (pair[0].clone(), pair[1].clone()),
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
        Value::String(root) if starts => vec![tree.join(root.to_os().unwrap_or_default())],
        _ => ["src/lib.rs", "src/main.rs"]
            .iter()
            .map(|name| library.join(name))
            .filter(|path| path.is_file())
            .collect(),
    };
    let mut names: Vec<&str> = plant.proof.split("::").collect();
    names.pop();
    let walk = ModuleWalk::new(if starts { tree } else { &library });
    let mut file = None;
    for source in sources {
        match walk.module_walk(&source, &names, true) {
            Ok(Some(walked)) => {
                let relative = walked.file().strip_prefix(tree).map_err(|_| {
                    format!(
                        "{} is not under {}",
                        walked.file().display(),
                        tree.display()
                    )
                })?;
                file = Some(relative.to_string_lossy().into_owned());
                break;
            }
            Ok(None) => {}
            Err(fault) if fault.class() == "Unreadable" => break,
            Err(fault) => return Err(walked_fault(&fault)),
        }
    }
    Ok(Place { file, root, sound })
}

fn walked_fault(fault: &Fault) -> String {
    format!("the module walk ended: {fault}")
}

/// `blobs` returns the bytes of each object `ids` names, in that order, through one
/// `git cat-file --batch`.
fn blobs(top: &Path, ids: &[String]) -> Result<Vec<Vec<u8>>, String> {
    let mut child = Command::new("git")
        .current_dir(top)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("git cat-file --batch cannot start: {error}"))?;
    let mut input = child
        .stdin
        .take()
        .ok_or("git cat-file --batch has no input")?;
    let request: Vec<u8> = ids
        .iter()
        .flat_map(|id| format!("{id}\n").into_bytes())
        .collect();
    let writer = std::thread::spawn(move || input.write_all(&request));
    let output = child
        .wait_with_output()
        .map_err(|error| format!("git cat-file --batch: {error}"))?;
    let written = writer
        .join()
        .map_err(|_| "git cat-file --batch: the writer ended".to_owned())?;
    written.map_err(|error| format!("git cat-file --batch: {error}"))?;
    if !output.status.success() {
        return Err(format!("git cat-file --batch ended with {}", output.status));
    }
    let mut rest = &output.stdout[..];
    let mut found = Vec::new();
    for id in ids {
        let end = rest
            .iter()
            .position(|&byte| byte == b'\n')
            .ok_or("git cat-file --batch ended early")?;
        let header = String::from_utf8_lossy(&rest[..end]).into_owned();
        let size: usize = header
            .rsplit(' ')
            .next()
            .and_then(|size| size.parse().ok())
            .filter(|_| header.starts_with(id.as_str()))
            .ok_or_else(|| format!("git cat-file --batch answered {header:?} for {id}"))?;
        let body = rest
            .get(end + 1..)
            .and_then(|body| body.get(..size))
            .ok_or("git cat-file --batch ended early")?;
        found.push(body.to_vec());
        rest = (end + 1)
            .checked_add(size)
            .and_then(|at| rest.get(at + 1..))
            .unwrap_or_default();
    }
    Ok(found)
}

/// `materialize` writes the library's tree at `commit` under `before`, each regular file with
/// its bytes.
///
/// # Errors
///
/// `materialize` returns an error for a link under `src/` whose target is absolute or leads out of
/// `before`, and for a failed write.
fn materialize(top: &Path, commit: &str, before: &Path) -> Result<(), String> {
    let Ok(listed) = git(
        top,
        &["ls-tree", "-r", "-z", "--full-tree", commit, "--", LIBRARY],
    ) else {
        return Ok(());
    };
    let mut entries = Vec::new();
    for entry in listed
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let entry = String::from_utf8_lossy(entry).into_owned();
        let Some((head, path)) = entry.split_once('\t') else {
            continue;
        };
        let fields: Vec<&str> = head.split(' ').collect();
        if let [mode, "blob", id] = fields[..] {
            entries.push((mode.to_owned(), id.to_owned(), path.to_owned()));
        }
    }
    let source = format!("{LIBRARY}/src/");
    entries.retain(|(mode, _, path)| mode != "120000" || path.starts_with(&source));
    let ids: Vec<String> = entries.iter().map(|(_, id, _)| id.clone()).collect();
    for ((mode, _, path), bytes) in entries.iter().zip(blobs(top, &ids)?) {
        let placed = before.join(path);
        if let Some(parent) = placed.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        if mode == "120000" {
            let target = String::from_utf8_lossy(&bytes).into_owned();
            let parent = Path::new(path)
                .parent()
                .map_or(String::new(), |parent| parent.display().to_string());
            if target.starts_with('/') || normpath(&format!("{parent}/{target}")).starts_with("..")
            {
                return Err(format!(
                    "{path} is a link to {target:?}, outside the extraction's directory"
                ));
            }
            symlink(&target, &placed).map_err(|error| format!("{}: {error}", placed.display()))?;
        } else {
            fs::write(&placed, &bytes).map_err(|error| format!("{}: {error}", placed.display()))?;
        }
    }
    Ok(())
}

fn parts(path: &str) -> Vec<&str> {
    let lead = path.starts_with('/').then_some("/");
    lead.into_iter()
        .chain(
            path.split('/')
                .filter(|part| !part.is_empty() && *part != "."),
        )
        .collect()
}

fn moved(plant: &Plant, was: &Place, now: &Place) -> Option<String> {
    let target = plant.target.as_ref()?;
    if !(crate::python::truthy(&was.sound) && crate::python::truthy(&now.sound)) {
        return Some(format!(
            "Cargo names no root file for the test target {}",
            json::line(target)
        ));
    }
    moved_file(Some(target), was, now)
}

fn moved_file(target: Option<&Value>, was: &Place, now: &Place) -> Option<String> {
    if was.file != now.file || (target.is_some() && now.file.is_none()) {
        let shown = |file: &Option<String>| file.clone().unwrap_or_else(|| "none".into());
        return Some(format!(
            "the proof's file was {} and is {}",
            shown(&was.file),
            shown(&now.file)
        ));
    }
    None
}

/// `due` returns the lines [`run`] prints for the change from the merge base of `base` and `HEAD`
/// to `HEAD` in the checkout at `top`. A changed path matching a `store_wide` entry (prefix match
/// for entries ending in `/`, exact match otherwise) makes the whole store due.
///
/// # Errors
///
/// `due` returns the error of a Git command it needs, of the base tree's extraction and of a
/// proof's walk.
fn due(top: &Path, base: &str, cargo: &str, store_wide: &[String]) -> Result<Vec<String>, String> {
    let resolved = top
        .canonicalize()
        .map_err(|error| format!("{}: {error}", top.display()))?;
    let top = resolved.as_path();
    let range = format!("{base}...HEAD");
    let listed = git(top, &["diff", "--name-only", "--no-renames", "-z", &range])?;
    let mut pieces: Vec<&[u8]> = listed.split(|&byte| byte == 0).collect();
    pieces.pop();
    let changed: Vec<(String, bool)> = pieces
        .iter()
        .map(|piece| match std::str::from_utf8(piece) {
            Ok(path) => (path.to_owned(), true),
            Err(_) => (String::from_utf8_lossy(piece).into_owned(), false),
        })
        .collect();
    let store = store(top)?;
    let roots = named(top, top, cargo)?;
    let mut proofs: Vec<Vec<Place>> = Vec::new();
    for plant in &store {
        proofs.push(vec![place(plant, top, roots.as_ref())?]);
    }
    let mut shifted: Vec<(usize, String)> = Vec::new();
    if changed
        .iter()
        .any(|(path, _)| path.starts_with(&format!("{LIBRARY}/")))
    {
        let held = git(top, &["merge-base", base, "HEAD"])?;
        let held = String::from_utf8_lossy(&held).trim().to_owned();
        let before =
            make_temp_dir("tmp", &std::env::temp_dir()).map_err(|error| error.to_string())?;
        let judged = (|| {
            materialize(top, &held, &before)?;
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
    let index = |name: &str| store.iter().position(|plant| plant.name == name);
    for (at_path, (path, utf8)) in changed.iter().enumerate() {
        let path = path.as_str();
        let pushed = (whole.len(), due.iter().map(Vec::len).sum::<usize>());
        let real = std::ffi::OsStr::from_bytes(pieces[at_path]);
        let split = parts(path);
        let in_store = split.len() >= 2 && split[0] == "verification" && split[1] == "plants";
        let wide = store_wide.iter().any(|name| {
            if name.ends_with('/') {
                path.starts_with(name.as_str())
            } else {
                path == name
            }
        });
        if wide || (in_store && split.len() < 4) {
            whole.push(path);
        } else if let Some(at) = in_store.then(|| index(split[2])).flatten() {
            due[at].push(path.to_owned());
            named[at] = true;
        } else if in_store && (top.join(real).exists() || top.join(STORE).join(split[2]).is_dir()) {
            whole.push(path);
        }
        for (at, plant) in store.iter().enumerate() {
            let named_file = plant
                .files
                .iter()
                .any(|file| matches!(file, Value::String(file) if file.to_str() == Some(path)));
            let proof = proofs[at].iter().any(|found| {
                found.file.as_deref() == Some(path)
                    || matches!(&found.root, Value::String(root) if root.to_str() == Some(path))
            });
            let targeted = plant.target.is_some()
                && (path == format!("{LIBRARY}/Cargo.toml") || proofs[at][0].sound == Value::Null);
            if named_file || proof || targeted {
                due[at].push(path.to_owned());
                named[at] = true;
            }
        }
        if !utf8 && pushed != (whole.len(), due.iter().map(Vec::len).sum::<usize>()) {
            return Err(format!(
                "the changed path {} is no UTF-8 and stands in a line to print",
                Text::from_os(real).repr()
            ));
        }
    }
    for (at, reason) in shifted {
        if !named[at] {
            due[at].push(reason);
            named[at] = true;
        }
    }
    let mut lines: Vec<String> = whole
        .iter()
        .map(|path| format!("due, the whole store: {path}"))
        .collect();
    let mut listed: Vec<(&str, &Vec<String>)> = store
        .iter()
        .zip(&due)
        .zip(&named)
        .filter(|(_, named)| **named)
        .map(|((plant, due), _)| (plant.name.as_str(), due))
        .collect();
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
