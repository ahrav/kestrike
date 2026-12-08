use std::env;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use crate::rust_lane::{marker, tree::Tree};

pub(super) const RUN: &str = "rust_lane_plants::role::plant_stand_in";
const CAMPAIGN_LIMIT: u64 = 4096;

pub(super) fn expected_cache() -> PathBuf {
    let key = kestrike_tools::python::hexdigest(b"implementer 0x41 part 0xd40 1.99.0");
    PathBuf::from(format!("home/.cache/kestrike-target/{}-plants", &key[..16]))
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
    let cache = expected_cache();
    same(&required("CARGO_TARGET_DIR")?, &root.join(&cache))?;
    Ok(cache.join("debug/campaign"))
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

fn stand_in(operation: &str) -> io::Result<()> {
    let tree = Tree::from_parent_fd(Path::new(&required("STUB_TREE")?))?;
    let root = PathBuf::from(required("STUB_FIXTURE")?);
    match operation {
        "build" => {
            tree.append(Path::new("cargo-calls"), text("PLANT_LOG")?.as_bytes())?;
            let path = target(&root)?;
            let (parent, leaf) = tree.parent(&path, true)?;
            let identity = parent.replace_identified(&leaf, b"#!/bin/sh\n")?;
            tree.replace(Path::new("cache-inode"), identity.as_bytes())
        }
        "allocate" => allocate(&tree, &root),
        "copy-part" => {
            let relative = handoff(&tree, &root)?;
            let (parent, leaf) = tree.parent(&relative, false)?;
            parent.create(&leaf, b"a part")
        }
        "handoff" => {
            let relative = handoff(&tree, &root)?;
            if let Some(bytes) = env::var_os("STUB_REBUILT") {
                let expected = tree
                    .optional(Path::new("cache-inode"), 128)?
                    .ok_or_else(|| io::Error::other("missing cache identity"))?;
                tree.rewrite(&target(&root)?, &expected, bytes.as_encoded_bytes())?;
            }
            let bytes = tree
                .optional(&relative, CAMPAIGN_LIMIT)?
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

#[test]
fn plant_stand_in() -> Result<(), String> {
    match env::var("STUB_PLANT_ROLE") {
        Ok(operation) => stand_in(&operation).map_err(|error| format!("{operation}: {error}")),
        Err(env::VarError::NotPresent) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}
