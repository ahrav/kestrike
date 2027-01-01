use std::env;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::rust_lane::{marker, tree::Tree};

pub(super) const RUN: &str = "rust_lane_plants::role::plant_stand_in";
pub(super) const TOKEN: &str = "role-token";
pub(super) const CALLS: &str = "cargo-calls";
pub(super) const PART: &str = "copied-part";
const CAMPAIGN_LIMIT: u64 = 4096;

/// `expected_cache` is the plants lane's target directory below the directory `lane` of a fixture, whose
/// checkout stands at `root` below it. The checkout's half of the name is the digest of its path, its
/// inode and the seconds of its birth, 0 where the file system keeps none.
pub(super) fn expected_cache(lane: &Path) -> PathBuf {
    let digest = kestrike_tools::python::hexdigest;
    let host = digest(b"implementer 0x41 part 0xd40 1.99.0");
    let top = lane.join("root").canonicalize().expect("the checkout");
    let held = top.metadata().expect("the checkout's status");
    let born = held.created().map_or(0, |born| {
        let since = born.duration_since(UNIX_EPOCH);
        since.expect("a birth behind the epoch").as_secs()
    });
    let named = format!("{}\n{} {born}\n", top.display(), held.ino());
    let checkout = digest(named.as_bytes());
    let name = format!("{}-{}-plants", &host[..16], &checkout[..16]);
    Path::new("home/.cache/kestrike-target").join(name)
}

fn required(name: &str) -> io::Result<OsString> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| io::Error::other(format!("{name} is missing")))
}

fn text(name: &str) -> io::Result<String> {
    env::var(name).map_err(io::Error::other)
}

fn same(actual: &OsString, expected: &Path) -> io::Result<()> {
    if actual != expected.as_os_str() {
        return Err(io::Error::other(format!(
            "unexpected operand {actual:?}; expected {expected:?}"
        )));
    }
    Ok(())
}

fn target(root: &Path) -> io::Result<PathBuf> {
    let cache = expected_cache(root);
    same(&required("CARGO_TARGET_DIR")?, &root.join(&cache))?;
    Ok(cache.join("debug/campaign"))
}

fn write_campaign(tree: &Tree, root: &Path, bytes: &[u8]) -> io::Result<()> {
    let path = target(root)?;
    tree.rewrite(&path, Path::new(&required("STUB_CAMPAIGN_FD")?), bytes)
}

fn allocate(tree: &Tree, root: &Path) -> io::Result<()> {
    let requested = required("STUB_TEMPLATE")?;
    same(&required("PLANT_OPERAND")?, Path::new(&requested))?;
    let parent = if requested == "/tmp/plants.XXXXXX" {
        tree.replace(Path::new("fallback-template"), b"/tmp/plants.XXXXXX\n")?;
        PathBuf::from("fallback")
    } else {
        Path::new(&requested)
            .strip_prefix(root)
            .map_err(io::Error::other)?
            .parent()
            .ok_or_else(|| io::Error::other("missing template parent"))?
            .to_owned()
    };
    let held = tree.directory(&parent)?;
    for _ in 0..16 {
        let token = marker();
        let name = format!("plants.{}", &token[token.len() - 6..]);
        match held.make_directory(name.as_ref()) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            outcome => outcome?,
        }
        let relative = parent.join(name).join("campaign");
        tree.create(
            Path::new("allocated"),
            relative.as_os_str().as_encoded_bytes(),
        )?;
        let mut output = OpenOptions::new().write(true).open("/proc/self/fd/3")?;
        output.write_all(
            root.join(relative.parent().unwrap())
                .as_os_str()
                .as_encoded_bytes(),
        )?;
        return output.write_all(b"\n");
    }
    Err(io::Error::other("could not allocate a campaign directory"))
}

fn handoff(tree: &Tree, root: &Path) -> io::Result<PathBuf> {
    let record = tree
        .optional(Path::new("allocated"), CAMPAIGN_LIMIT)?
        .ok_or_else(|| io::Error::other("missing campaign allocation"))?;
    let relative = PathBuf::from(OsString::from_vec(record));
    same(&required("PLANT_OPERAND")?, &root.join(&relative))?;
    Ok(relative)
}

/// `held_tree` opens the tree that `STUB_TREE` holds and checks it against `STUB_TREE_ID` and the
/// role token, then checks that `STUB_FIXTURE` names that same directory by device and inode. Each
/// role writes through the returned tree, and a role that takes an operand checks it against the
/// returned path or, for `allocate`, against the template it is given.
fn held_tree() -> io::Result<(Tree, PathBuf)> {
    let identity = required("STUB_TREE_ID")?;
    let tree = Tree::from_parent_fd(Path::new(&required("STUB_TREE")?), &identity)?;
    let given = required("STUB_PLANT_TOKEN")?;
    let written = tree
        .optional(Path::new(TOKEN), CAMPAIGN_LIMIT)?
        .ok_or_else(|| io::Error::other("the held tree has no role token"))?;
    if written != given.as_encoded_bytes() {
        return Err(io::Error::other("the role's token is not the held tree's"));
    }
    let root = PathBuf::from(required("STUB_FIXTURE")?);
    Tree::from_parent_fd(&root, &identity)
        .map_err(|error| io::Error::other(format!("STUB_FIXTURE: {error}")))?;
    Ok((tree, root))
}

fn stand_in(operation: &str) -> io::Result<()> {
    let (tree, root) = held_tree()?;
    match operation {
        "build" => {
            tree.append(
                Path::new(CALLS),
                Path::new(&required("STUB_CALLS_FD")?),
                text("PLANT_LOG")?.as_bytes(),
            )?;
            write_campaign(&tree, &root, b"#!/bin/sh\n")
        }
        "allocate" => allocate(&tree, &root),
        "copy-part" => {
            let relative = handoff(&tree, &root)?;
            let (parent, leaf) = tree.parent(&relative, false)?;
            parent.create(&leaf, b"a part")?;
            tree.create(Path::new(PART), relative.as_os_str().as_encoded_bytes())
        }
        "handoff" => {
            let relative = handoff(&tree, &root)?;
            if let Some(bytes) = env::var_os("STUB_REBUILT") {
                write_campaign(&tree, &root, bytes.as_encoded_bytes())?;
            }
            let bytes = tree
                .optional_executable(&relative, CAMPAIGN_LIMIT)?
                .ok_or_else(|| io::Error::other("missing handed-off campaign"))?;
            tree.replace(Path::new("campaign-ran"), &bytes)
        }
        "score" => {
            let (parent, leaf) = tree.parent(Path::new("root/target/plants/score.json"), true)?;
            parent.create(&leaf, required("STUB_SCORE")?.as_encoded_bytes())
        }
        "judge" | "argv" | "toolchain" => {
            let mut bytes = Vec::new();
            io::stdin()
                .take(CAMPAIGN_LIMIT + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > CAMPAIGN_LIMIT {
                return Err(io::Error::other("role record exceeds its limit"));
            }
            tree.replace(Path::new(operation), &bytes)
        }
        _ => Err(io::Error::other(format!(
            "unknown plant stand-in {operation}"
        ))),
    }
}

fn acknowledge(operation: &str) -> io::Result<()> {
    let Some(named) = env::var_os("STUB_PLANT_ACK") else {
        return Ok(());
    };
    let descriptor: u32 = named
        .to_str()
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| io::Error::other("STUB_PLANT_ACK names no descriptor"))?;
    OpenOptions::new()
        .write(true)
        .open(format!("/proc/self/fd/{descriptor}"))?
        .write_all(format!("role {operation} done\n").as_bytes())
}

#[test]
fn plant_stand_in() -> Result<(), String> {
    match env::var("STUB_PLANT_ROLE") {
        Ok(operation) => stand_in(&operation)
            .and_then(|()| acknowledge(&operation))
            .map_err(|error| format!("{operation}: {error}")),
        Err(env::VarError::NotPresent) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}
