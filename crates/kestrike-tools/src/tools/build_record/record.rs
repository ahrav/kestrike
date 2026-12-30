//! The record's text and its write.
//!
//! RECORD-FORM: a record is these lines, each ended by a line feed:
//!
//! ```text
//! build-record=1
//! source-revision=<the commit's full name>
//! output=<name> executable-sha256=<digest> set-printed-by=<digest>
//! output=kestrike-owner executable-sha256=<digest> set-printed-by=<digest> because=it-prints-none
//! format-set=1
//! executable-sha256=<digest>
//! family=<name> reads=<low>-<high> writes=<low>-<high>
//! ```
//!
//! One `output=` line stands for each output, in the order of the outputs' names, and behind
//! them each print whole, in the order of the names of the outputs that printed. An output that
//! printed its set names its own digest twice. The owner's line names the inspector's digest
//! as the file whose print stands for it, and says why. `kestrike-inspect formats built` reads
//! this form and refuses a record that departs from it.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use super::outputs::Output;
use super::{INSPECTOR, OWNER};
use crate::guest_binder::sha256;

/// The record of `outputs`, which stand in the order of their names, at the revision `commit`,
/// with `prints`, the whole print of each output that printed, in the same order
/// (RECORD-FORM).
///
/// # Panics
///
/// `text` panics where `outputs` holds no inspector. The tool's table of programs lists the
/// inspector, and the run reaches this call only with an output for each listed program.
pub(super) fn text(commit: &str, outputs: &[Output], prints: &[(&str, String)]) -> String {
    let inspector = outputs.iter().find(|output| output.name == INSPECTOR);
    let inspector = &inspector.expect("the inspector is an output").digest;
    let mut text = format!("build-record=1\nsource-revision={commit}\n");
    for Output { name, digest, .. } in outputs {
        text.push_str(&format!("output={name} executable-sha256={digest} "));
        match *name == OWNER {
            false => text.push_str(&format!("set-printed-by={digest}\n")),
            true => text.push_str(&format!(
                "set-printed-by={inspector} because=it-prints-none\n"
            )),
        }
    }
    for (_, print) in prints {
        text.push_str(print);
    }
    text
}

/// Writes `text` as a new file at `path` and returns the SHA-256 of the text.
///
/// # Errors
///
/// The error of the open, an entry that stands at `path` among its causes, and of the write.
pub(super) fn write(path: &Path, text: &str) -> io::Result<String> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(text.as_bytes())?;
    sha256(text.as_bytes())
}
