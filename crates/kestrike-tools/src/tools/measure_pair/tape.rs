//! [`Tape::of`] gives the rows of the tape that `measure::tape::write` writes for a workload file
//! and a seed, section by section, so a samples file is held to the bytes the tape tool prints.

use crate::measure::reader::{self, Value};
use crate::measure::tape::{self, TapeError};
use crate::measure::workload::Workload;

/// The refusal of a seed that the workload file does not list.
pub(super) const NO_SEED: &str = "the seed is none of the workload file's seeds";

/// One row of a tape section: its key, the key's class and, in the open section, its offset
/// from the phase's start; 0 in the other sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Step {
    pub(super) offset_us: u64,
    pub(super) key: u64,
    pub(super) class: usize,
}

#[derive(Debug, Default)]
pub(super) struct Tape {
    pub(super) load: Vec<Step>,
    pub(super) open: Vec<Step>,
    pub(super) saturation: Vec<Step>,
}

impl Tape {
    /// # Errors
    ///
    /// A `seed` that is none of the workload file's, and a tape line outside the tape's form.
    pub(super) fn of(workload: &Workload, seed: u64) -> Result<Tape, String> {
        let mut text = Vec::new();
        match tape::write(workload, seed, &mut text) {
            Ok(()) => {}
            Err(TapeError::Seed) => return Err(NO_SEED.to_owned()),
            Err(TapeError::Write(error)) => return Err(format!("the tape is not built: {error}")),
        }
        let mut tape = Tape::default();
        let mut section = None;
        let lines = text.split(|&byte| byte == b'\n');
        for line in lines.skip(1).filter(|line| !line.is_empty()) {
            let step = match reader::parse(line) {
                Ok(Value::Object(members)) => {
                    section = members.iter().find_map(|member| match member {
                        (name, Value::Text(word)) if name == "section" => Some(word.clone()),
                        _ => None,
                    });
                    continue;
                }
                Ok(Value::Array(items)) => step(&items),
                _ => None,
            };
            let rows = match section.as_deref() {
                Some("load") => &mut tape.load,
                Some("open") => &mut tape.open,
                Some("saturation") => &mut tape.saturation,
                _ => return Err("the tape holds a row outside its three sections".to_owned()),
            };
            rows.push(step.ok_or("the tape holds a row outside its form")?);
        }
        Ok(tape)
    }
}

/// A tape row `[offset_us,op,key,class,count]`, whose offset is `null` outside the open section.
fn step(items: &[Value]) -> Option<Step> {
    let [offset, _, Value::Integer(key), Value::Integer(class), _] = items else {
        return None;
    };
    let offset_us = match offset {
        Value::Null => 0,
        Value::Integer(offset) => *offset,
        _ => return None,
    };
    Some(Step {
        offset_us,
        key: *key,
        class: usize::try_from(*class).ok()?,
    })
}
