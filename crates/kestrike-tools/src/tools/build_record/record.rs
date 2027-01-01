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
//! this form and refuses a record that departs from it. The reader holds the form's two names
//! as this tool does, [`OWNER`] and [`INSPECTOR`]: it takes `because=it-prints-none` on the
//! line of the output named `kestrike-owner` alone, and holds the digest that line names to
//! the output named `kestrike-inspect`.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use super::outputs::Output;
use super::prints::rows;
use super::{INSPECTOR, OWNER};
use crate::guest_binder::sha256;
use crate::host_stop::{Files, sync_directory};
use crate::measure::sha256::is_hex;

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

/// The revision of the build record `text` and the SHA-256 of its owner's file, for a text that is one
/// record from its first line to its last: the two head lines, the output lines, one of them the
/// owner's under the inspector's print, and then the print of each other output in the order of those
/// lines. None for every other text, one that is cut short ahead of another record among them. A
/// record carries no signature, so a whole one states its two values together and proves neither.
pub(crate) fn owner_line(text: &str) -> Option<(&str, &str)> {
    let stated = text.strip_prefix("build-record=1\nsource-revision=")?;
    let (revision, mut rest) = stated.split_once('\n')?;
    let (mut printing, mut owner) = (Vec::new(), None);
    while let Some(line) = rest.strip_prefix("output=") {
        let (line, behind) = line.split_once('\n')?;
        let (name, digests) = line.split_once(" executable-sha256=")?;
        let (own, set) = digests.split_once(" set-printed-by=")?;
        let own = Some(own).filter(|own| is_hex(own))?;
        match set.strip_suffix(" because=it-prints-none") {
            Some(set) if name == OWNER && owner.is_none() => owner = Some((own, set)),
            None if name != OWNER && own == set => printing.push((name, own)),
            _ => return None,
        }
        rest = behind;
    }
    for (_, digest) in &printing {
        let end = rest.find("\nformat-set=").map_or(rest.len(), |at| at + 1);
        let (print, behind) = rest.split_at(end);
        rows(print, digest)?;
        rest = behind;
    }
    let (owner, print) = owner?;
    (rest.is_empty() && printing.contains(&(INSPECTOR, print))).then_some((revision, owner))
}

/// The name under which the record's text is written, beside the record's own name.
const WRITING: &str = "build-record.writing";

/// Writes `text` as the record at `path` and returns the SHA-256 of the text. The text is
/// written to a new file of the name [`WRITING`] in the record's directory and synced there,
/// that file is given the record's name by a hard link, which refuses a name at which an entry
/// stands, the first name is removed, and the directory is synced: the record's name stands
/// only behind a whole write whose bytes were synced, and a call that returns the digest has
/// synced the directory with the record's name in it. Each sync holds as far as the file
/// system keeps what was synced, and nothing above the record's directory is synced. A power
/// loss ahead of the directory's sync can leave the first name beside no record, or neither
/// name; a record that it leaves is whole, beside the first name or alone. The file's sync is
/// [`Files::fsync`] of `files`, and the directory's open and sync are those of
/// [`sync_directory`] through `files`; the first name's open, the write, the link and the
/// removal are the system's own.
///
/// # Errors
///
/// The error of the first name's open, an entry that stands there among its causes, of the
/// write, of the file's sync, of the link, an entry that stands at `path` among its causes, of
/// the removal, and of the directory's open or sync. A failed write or a failed sync of the
/// file can leave the first name with a part of the text or with all of it, a failed removal
/// leaves it beside the whole record, and a failed open or sync of the directory leaves the
/// whole record alone, its name not known to be synced.
pub(super) fn write(files: &impl Files, path: &Path, text: &str) -> io::Result<String> {
    let writing = path.with_file_name(WRITING);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&writing)?;
    file.write_all(text.as_bytes())?;
    files.fsync(&file)?;
    drop(file);
    fs::hard_link(&writing, path)?;
    fs::remove_file(&writing)?;
    // A path of one name lies in the working directory.
    let above = path.parent().filter(|above| !above.as_os_str().is_empty());
    sync_directory(files, above.unwrap_or(Path::new(".")))?;
    sha256(text.as_bytes())
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
