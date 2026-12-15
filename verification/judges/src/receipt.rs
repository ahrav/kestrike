use std::fs::{self, DirBuilder, File};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Judged, refuse};

pub struct Target {
    receipt: PathBuf,
    evidence: PathBuf,
}

impl Target {
    pub fn receipt(&self) -> &Path {
        &self.receipt
    }

    pub fn evidence(&self) -> &Path {
        &self.evidence
    }
}

fn absent(path: &Path) -> Judged<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(refuse(format!("{} exists", path.display()))),
        Err(error) => Err(refuse(format!("{}: {error}", path.display()))),
    }
}

pub fn target(root: &Path, file: &Path) -> Judged<Target> {
    let name = file
        .file_name()
        .filter(|_| !file.as_os_str().as_encoded_bytes().ends_with(b"/"))
        .ok_or_else(|| refuse(format!("the receipt {} names no file", file.display())))?;
    let parent = match file.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent = parent.canonicalize().map_err(|error| {
        refuse(format!(
            "the receipt's directory {}: {error}",
            parent.display()
        ))
    })?;
    if parent.starts_with(root) {
        return Err(refuse(format!(
            "the receipt {} lies in the root",
            file.display()
        )));
    }
    let receipt = parent.join(name);
    let mut evidence = receipt.clone().into_os_string();
    evidence.push(".evidence");
    let evidence = PathBuf::from(evidence);
    absent(&receipt)?;
    Ok(Target { receipt, evidence })
}

pub fn reserve(target: &Target) -> Judged<()> {
    DirBuilder::new()
        .mode(0o700)
        .create(&target.evidence)
        .map_err(|error| refuse(format!("{}: {error}", target.evidence.display())))
}

fn text(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("a JSON value serializes");
    text.push('\n');
    text
}

pub fn record(dir: &Path, value: &Value) -> Judged<()> {
    crate::phase::write(&dir.join("record.json"), &text(value))
}

pub fn publish(target: &Target, value: &Value) -> Judged<()> {
    let path = target.receipt();
    let fail = |error: std::io::Error| refuse(format!("the receipt {}: {error}", path.display()));
    let parent = path.parent().expect("a receipt path has a parent");
    let mut staged = path.as_os_str().to_owned();
    staged.push(format!(".{}.staged", std::process::id()));
    let staged = PathBuf::from(staged);
    let mut file = File::create_new(&staged).map_err(fail)?;
    let written = file
        .write_all(text(value).as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::hard_link(&staged, path));
    let _ = fs::remove_file(&staged);
    written.map_err(fail)?;
    File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(fail)
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
