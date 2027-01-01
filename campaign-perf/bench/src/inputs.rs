//! Contract input directories use checkout-relative paths. Each directory's `workload.json` specifies the run's device kind.

use std::fs;
use std::path::{Path, PathBuf};

use crate::json::Value;

pub(crate) const WORKLOAD: &str = "workload.json";

pub(crate) const SHAPE: &str = "shape.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Ebs,
    Nvme,
    Hdd,
}

impl Kind {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Ebs => "ebs",
            Self::Nvme => "nvme",
            Self::Hdd => "hdd",
        }
    }

    pub(crate) const fn compare(self, whole: bool) -> &'static str {
        match (self, whole) {
            (Self::Nvme, false) => "edges",
            (Self::Nvme, true) | (Self::Ebs | Self::Hdd, _) => "whole",
        }
    }

    pub(crate) fn of(workload: &Value) -> Result<Self, String> {
        let word = workload.member("kind").and_then(Value::text);
        let word = word.ok_or("the workload states no kind as a string")?;
        let known = [Self::Ebs, Self::Nvme, Self::Hdd];
        let kind = known.into_iter().find(|kind| kind.word() == word);
        kind.ok_or_else(|| {
            format!("the workload's kind is {word:?}, and a unit runs ebs, nvme or hdd")
        })
    }
}

pub(crate) fn directory(text: &str) -> Result<(), String> {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
    let name = |name: &str| !matches!(name, "" | "." | "..") && name.bytes().all(plain);
    match text.split('/').all(name) {
        true => Ok(()),
        false => Err(format!(
            "{text:?} is no path of plain names below the checkout root"
        )),
    }
}

/// `placed` returns `text` below `top` where each of its names is a directory and no link.
pub(crate) fn placed(top: &Path, text: &str) -> Result<PathBuf, String> {
    directory(text)?;
    let mut at = top.to_owned();
    for name in text.split('/') {
        at.push(name);
        match fs::symlink_metadata(&at) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(format!("{} is no directory", at.display())),
            Err(error) => return Err(format!("{} cannot be read: {error}", at.display())),
        }
    }
    Ok(at)
}
