//! Contract input directories use checkout-relative paths. Each directory's `workload.json` specifies the run's device kind.

use crate::json::Value;

pub(crate) const WORKLOAD: &str = "workload.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Ebs,
    Nvme,
}

impl Kind {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Ebs => "ebs",
            Self::Nvme => "nvme",
        }
    }

    pub(crate) fn of(workload: &Value) -> Result<Self, String> {
        let word = workload.member("kind").and_then(Value::text);
        let word = word.ok_or("the workload states no kind as a string")?;
        let known = [Self::Ebs, Self::Nvme];
        let kind = known.into_iter().find(|kind| kind.word() == word);
        kind.ok_or_else(|| format!("the workload's kind is {word:?}, and a unit runs ebs or nvme"))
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
