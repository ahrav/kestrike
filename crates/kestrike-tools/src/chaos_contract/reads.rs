//! The validator reads each file once per check through [`Files`].

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use sha1::Sha1;
use sha2::Sha256;

use crate::chaos_judges::core::{EVIDENCE_BYTES, LEDGER_BYTES, NESTING, ParseError, nesting};
use crate::environ::Environ;
use crate::git;
use crate::json::{self, Object, Text, Value};
use crate::python::hexdigest;
use crate::red_green::tree;
use crate::text::text;

/// The bound on the ledger, a frozen ledger, the project file and a claim file.
pub const LEDGER_BOUND: u64 = LEDGER_BYTES;
/// `EVIDENCE_BOUND` limits Git output and reads of files outside the scope of [`LEDGER_BOUND`].
pub const EVIDENCE_BOUND: u64 = EVIDENCE_BYTES;

/// The one line a check that ends early prints on standard error before it exits 2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal(Text);

impl Refusal {
    pub fn fatal(message: Text) -> Self {
        Self(text!("validate_contract: ", message))
    }

    /// `failed` is the refusal of an unclassified failure, which leaves the contract's verdict
    /// undecided.
    pub fn failed(words: Text) -> Self {
        Self::fatal(text!(
            "the check itself failed and decided nothing: ",
            words
        ))
    }

    pub fn line(&self) -> &Text {
        &self.0
    }
}

fn embedded_nul() -> Refusal {
    Refusal::failed(Text::from("ValueError: embedded null byte"))
}

fn large(path: &Path, bound: u64) -> Refusal {
    Refusal::fatal(text!(
        Text::from_os(path.as_os_str()),
        " holds more than ",
        bound.to_string(),
        " bytes"
    ))
}

#[derive(Debug)]
enum Entry {
    /// The last name is a link; the bytes are its target's.
    Link(Vec<u8>),
    Regular {
        executable: bool,
        data: Vec<u8>,
        sha256: String,
    },
    /// A directory, a FIFO, a device or a socket.
    Other,
    /// The open, the status call or the read failed.
    Failed,
}

/// `read` opens `path` once with `O_NOFOLLOW | O_NONBLOCK`, returns a final link's target bytes, checks
/// the file type on the open descriptor and reads at most `bound + 1` bytes of a regular file.
fn read(path: &Path, bound: u64) -> Result<Entry, Refusal> {
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Ok(fs::read_link(path)
                .map(|target| Entry::Link(target.into_os_string().into_encoded_bytes()))
                .unwrap_or(Entry::Failed));
        }
        Err(_) => return Ok(Entry::Failed),
    };
    let Ok(status) = file.metadata() else {
        return Ok(Entry::Failed);
    };
    if !status.is_file() {
        return Ok(Entry::Other);
    }
    let mut data = Vec::new();
    if file
        .take(bound.saturating_add(1))
        .read_to_end(&mut data)
        .is_err()
    {
        return Ok(Entry::Failed);
    }
    if u64::try_from(data.len()).map_or(true, |count| count > bound) {
        return Err(large(path, bound));
    }
    let executable = status.permissions().mode() & 0o100 != 0;
    let sha256 = hexdigest(&data);
    Ok(Entry::Regular {
        executable,
        data,
        sha256,
    })
}

/// `parsed` reads strict UTF-8 as one JSON document, where a member named twice keeps its first place
/// and its last value, and refuses nesting past [`NESTING`].
fn parsed(data: &[u8]) -> Result<Value, ParseError> {
    let text =
        std::str::from_utf8(data).map_err(|error| ParseError::Unicode(error.valid_up_to()))?;
    let value = json::parse(text).map_err(|error| match error.reason() {
        json::DEPTH_REASON => ParseError::Deep,
        json::DIGITS_REASON => ParseError::Digits(error),
        _ => ParseError::Syntax(error),
    })?;
    if nesting(&value) > NESTING {
        return Err(ParseError::Deep);
    }
    Ok(value)
}

/// For one check, `Files` answers repeated requests for each path from that path's first read, a
/// failed one included.
#[derive(Debug, Default)]
pub struct Files {
    entries: HashMap<PathBuf, Entry>,
}

impl Files {
    pub fn new() -> Self {
        Self::default()
    }

    /// # Errors
    ///
    /// A path with a NUL, and a regular file past [`EVIDENCE_BOUND`], end the check.
    fn entry(&mut self, path: &Path) -> Result<&Entry, Refusal> {
        if path.as_os_str().as_bytes().contains(&0) {
            return Err(embedded_nul());
        }
        if !self.entries.contains_key(path) {
            let entry = read(path, EVIDENCE_BOUND)?;
            self.entries.insert(path.to_owned(), entry);
        }
        Ok(&self.entries[path])
    }

    /// # Errors
    ///
    /// As [`Files::entry`].
    pub fn sha256_file(&mut self, path: &Path) -> Result<Option<String>, Refusal> {
        Ok(match self.entry(path)? {
            Entry::Regular { sha256, .. } => Some(sha256.clone()),
            _ => None,
        })
    }

    /// `tree_mode` is the mode Git records for the entry: a link, a regular file with the owner's
    /// execute bit, another regular file, or the empty text for every other entry and a failed read.
    ///
    /// # Errors
    ///
    /// As [`Files::entry`].
    pub fn tree_mode(&mut self, path: &Path) -> Result<&'static str, Refusal> {
        Ok(match self.entry(path)? {
            Entry::Link(_) => tree::LINK,
            Entry::Regular {
                executable: true, ..
            } => tree::EXECUTABLE,
            Entry::Regular { .. } => tree::FILE,
            Entry::Other | Entry::Failed => "",
        })
    }

    /// `blob_id` is the Git object id of a link's target or a regular file's bytes, under SHA-256 where
    /// `like` holds 64 code points and SHA-1 otherwise; `unreadable` for every other entry and a failed
    /// read. The header counts the bytes read.
    ///
    /// # Errors
    ///
    /// As [`Files::entry`].
    pub fn blob_id(&mut self, path: &Path, like: &Text) -> Result<String, Refusal> {
        let wide = like.len() == 64;
        Ok(match self.entry(path)? {
            Entry::Link(data) | Entry::Regular { data, .. } if wide => {
                tree::blob_id::<Sha256>(data)
            }
            Entry::Link(data) | Entry::Regular { data, .. } => tree::blob_id::<Sha1>(data),
            Entry::Other | Entry::Failed => "unreadable".to_owned(),
        })
    }

    /// `read_object` is the JSON object a regular file holds, with the digest of its bytes. It gives none
    /// for a path with a NUL, an entry that is no regular file, a failed read, bytes that are no strict
    /// UTF-8 or no JSON, a document past [`NESTING`] and a value that is no object.
    ///
    /// # Errors
    ///
    /// A regular file past [`EVIDENCE_BOUND`] ends the check.
    pub fn read_object(&mut self, path: &Path) -> Result<Option<(Object, String)>, Refusal> {
        if path.as_os_str().as_bytes().contains(&0) {
            return Ok(None);
        }
        Ok(match self.entry(path)? {
            Entry::Regular { data, sha256, .. } => match parsed(data) {
                Ok(Value::Object(object)) => Some((object, sha256.clone())),
                _ => None,
            },
            _ => None,
        })
    }
}

/// `load` follows symbolic links and opens `path` once with `O_NONBLOCK`. It reads up to
/// `LEDGER_BOUND + 1` bytes to detect an oversize file, and on success returns the JSON object and the
/// digest of the file's bytes.
///
/// # Errors
///
/// `cannot read <path>: <words>` for a failed open or read, an entry that is no regular file, bytes that
/// are no strict UTF-8 or no JSON and a document past [`NESTING`]; `<path> holds more than <bound>
/// bytes`; `<path> is not a JSON object`.
pub fn load(path: &Text) -> Result<(Object, String), Refusal> {
    let cannot = |words: Text| Refusal::fatal(text!("cannot read ", path, ": ", words));
    let Some(name) = path.to_os() else {
        return Err(cannot(Text::from(
            "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
        )));
    };
    if name.as_bytes().contains(&0) {
        return Err(cannot(Text::from("ValueError: embedded null byte")));
    }
    let name = Path::new(&name);
    let system = |error: std::io::Error| cannot(text!("OSError: ", error.to_string()));
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(name)
        .map_err(system)?;
    if !file.metadata().map_err(system)?.is_file() {
        return Err(cannot(Text::from(
            "OSError: the path names no regular file",
        )));
    }
    let mut data = Vec::new();
    file.take(LEDGER_BOUND.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(system)?;
    if u64::try_from(data.len()).map_or(true, |count| count > LEDGER_BOUND) {
        return Err(large(name, LEDGER_BOUND));
    }
    match parsed(&data) {
        Ok(Value::Object(object)) => Ok((object, hexdigest(&data))),
        Ok(_) => Err(Refusal::fatal(text!(path, " is not a JSON object"))),
        Err(error) => Err(cannot(text!(error.class(), ": ", error.to_string()))),
    }
}

/// `git` starts one child, `git -C <root> <arguments>` in `environ`, with the null device as its
/// standard input, and waits indefinitely for the child to exit. Exit 0 gives the standard output
/// bytes; every other end, a signal included, gives the first line of the stripped standard error,
/// decoded with replacement characters and cut to 200 code points, or `git gave no reason`.
///
/// # Errors
///
/// `git` returns a [`Refusal`] if the child fails to start or exits successfully with more than
/// [`EVIDENCE_BOUND`] bytes on standard output.
pub fn git(
    environ: &Environ,
    root: &Path,
    arguments: &[&OsStr],
) -> Result<Result<Vec<u8>, Text>, Refusal> {
    let mut words: Vec<&OsStr> = vec![OsStr::new("-C"), root.as_os_str()];
    words.extend_from_slice(arguments);
    let output = git::output(environ, &words)
        .map_err(|error| Refusal::failed(text!("OSError: ", error.to_string())))?;
    if !output.status.success() {
        let said = Text::from(String::from_utf8_lossy(&output.stderr).into_owned()).strip();
        let reason = match said.splitlines().first() {
            Some(first) => Text::from_code_points(first.code_points().take(200))
                .expect("the code points of a text"),
            None => Text::from("git gave no reason"),
        };
        return Ok(Err(reason));
    }
    if u64::try_from(output.stdout.len()).map_or(true, |count| count > EVIDENCE_BOUND) {
        let shown: Vec<Text> = words.iter().map(|word| Text::from_os(word)).collect();
        return Err(Refusal::fatal(text!(
            "the output of git ",
            Text::join(" ", &shown),
            " holds more than ",
            EVIDENCE_BOUND.to_string(),
            " bytes"
        )));
    }
    Ok(Ok(output.stdout))
}

#[cfg(test)]
#[path = "reads_tests.rs"]
mod tests;
