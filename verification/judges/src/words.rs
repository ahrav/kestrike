use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::{Judged, refuse};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Live,
    Mutant,
    Replay(PathBuf),
}

impl Mode {
    pub fn name(&self) -> &'static str {
        match self {
            Mode::Live => "live",
            Mode::Mutant => "mutant",
            Mode::Replay(_) => "replay",
        }
    }
}

#[derive(Debug)]
pub struct Words {
    pub row: String,
    pub own: Vec<String>,
    pub selected: BTreeMap<String, String>,
    pub receipt: PathBuf,
    pub mode: Mode,
}

pub fn row_id(id: &str) -> bool {
    !id.is_empty()
        && id.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

pub fn parse(selectors: &[&str], args: impl IntoIterator<Item = OsString>) -> Judged<Words> {
    let mut texts = Vec::new();
    for arg in args.into_iter().skip(1) {
        let text = arg
            .into_string()
            .map_err(|arg| refuse(format!("a word is not UTF-8: {}", arg.to_string_lossy())))?;
        texts.push(text);
    }
    let mut texts = texts.into_iter();
    texts.next().ok_or_else(|| refuse("no launcher path"))?;
    let mut own = Vec::new();
    let (mut receipt, mut mutant, mut evidence) = (None, false, None);
    while let Some(word) = texts.next() {
        let mut value = |slot: &mut Option<PathBuf>| match (slot.is_some(), texts.next()) {
            (false, Some(path)) if !path.is_empty() => {
                *slot = Some(PathBuf::from(path));
                Ok(())
            }
            _ => Err(refuse(format!("{word} needs one value and occurs once"))),
        };
        match word.as_str() {
            "--receipt" => value(&mut receipt)?,
            "--evidence" => value(&mut evidence)?,
            "--mutant" if !mutant => mutant = true,
            "--mutant" => return Err(refuse("--mutant occurs twice")),
            _ => own.push(word),
        }
    }
    let receipt = receipt.ok_or_else(|| refuse("no --receipt FILE"))?;
    let mode = match (mutant, evidence) {
        (false, None) => Mode::Live,
        (true, None) => Mode::Mutant,
        (false, Some(dir)) => Mode::Replay(dir),
        (true, Some(_)) => return Err(refuse("--mutant and --evidence exclude each other")),
    };
    let row = own.first().cloned().ok_or_else(|| refuse("no row id"))?;
    if !row_id(&row) {
        return Err(refuse(format!("{row} is no row id")));
    }
    let mut selected = BTreeMap::new();
    let mut pairs = own[1..].chunks(2);
    for pair in pairs.by_ref() {
        let [flag, value] = pair else {
            return Err(refuse(format!("{} needs a value", pair[0])));
        };
        if !selectors.contains(&flag.as_str()) {
            return Err(refuse(format!("unknown word {flag}")));
        }
        if selected.insert(flag.clone(), value.clone()).is_some() {
            return Err(refuse(format!("{flag} occurs twice")));
        }
    }
    if let Some(missing) = selectors.iter().find(|flag| !selected.contains_key(**flag)) {
        return Err(refuse(format!("no {missing} word")));
    }
    Ok(Words {
        row,
        own,
        selected,
        receipt,
        mode,
    })
}

pub fn name(text: &str, dash: bool) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || (dash && b == b'-'))
}

pub fn test_path(text: &str) -> bool {
    text.split("::").all(|segment| name(segment, false))
}
