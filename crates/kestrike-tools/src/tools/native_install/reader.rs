//! The one reader of `pkg-config`'s answers: the list of the queries, the closed form of an answer as a
//! table, the one check that refuses every answer outside that form, and the start of a query. The word
//! `answer` of the tool `native-install` reads through this module, and the build script and the
//! library's cases of `spdk-sys` include this file by its path, so
//! the build, the selector, the link plan, `native/install.sh record`, `regenerate.sh` and the lane script
//! take an answer's words from one rule and split no answer themselves. The file stands among the
//! tools crate's sources, so each list of that crate's build inputs holds it.
//!
//! `pkg-config` writes an answer from an install's metadata files, which this crate does not write. The
//! reader therefore states one closed form and refuses every answer outside it by the query's name, ahead
//! of any reading of its words:
//!
//! | Row | The closed form of an answer |
//! | --- | --- |
//! | A1 | The query is one of [`BUILD`] and [`LANE`], and its process starts and exits 0. A query that answers by this row alone ([`Holds::Status`], the lane's `--exists`) has no row below: the reader reads nothing it prints. |
//! | A2 | The answer holds at most [`ANSWER_BYTES_MAX`] bytes, a working value: the largest answer of a pinned install, libdpdk's static libraries, holds 1,069. The read ends one byte past the bound. Standard error is read to the same bound and closed there: a process that wrote more to it and did not exit 0 is refused by this row, and one that exits 0 is judged by its answer. |
//! | A3 | The answer's last byte is a line feed. |
//! | A4 | Each byte ahead of that line feed is a space (0x20) or a word byte ([`word_byte`]): 0x21 to 0x7E without the backslash (0x5C). A second line feed is neither. |
//! | A5 | A word is a maximal run of word bytes. Spaces part the words, and several spaces part as one does. |
//! | A6 | The answer of a query of one value ([`Holds::Word`], [`Holds::Directory`]) is exactly one word. |
//! | A7 | The answer of a directory variable ([`Holds::Directory`]), libdpdk's library directory and its include root, is one word that opens with a slash. The build and the lane script ask both, `native/install.sh record` and `regenerate.sh` the include root alone, and the digest script is given it: each would resolve a relative path from a working directory of its own. |
//!
//! pkgconf 1.8.0, the `pkg-config` the rows were measured on, prints a variable's value byte for byte as
//! the metadata file holds it. In a flags answer it writes a backslash ahead of a space inside one flag, a
//! control byte, 0x7F, each byte at or above 0x80 and the characters `[`, `]`, `&`, `%`, `;`, `{`, `}`,
//! `!`, `*`, `?`, `<`, `>`, `|` and the backquote; it drops a backslash of a path and turns a tab into a
//! space. Row A4 so refuses an install under a path that is not plain ASCII, by the byte in a variable's
//! answer or by the backslash in a flags answer, and no reader takes an escaped word apart or reads a byte
//! of it as another character. A word holds no white space and no line feed, so the word `answer` prints
//! an answer's words one a line, and a script reads each line as one word.
//!
//! The reader starts `pkg-config` under its caller's `PATH` and the two search path variables and no
//! other variable, so an answer is the install's metadata read by that program alone: no variable of
//! the caller that pkgconf reads changes it.

use std::env;
use std::ffi::OsStr;
use std::io::{self, Read as _};
use std::process::{Child, Command, Stdio};
use std::string::{String, ToString};
use std::thread;
use std::vec::Vec;

/// The most bytes of an answer (row A2).
pub const ANSWER_BYTES_MAX: usize = 65_536;

/// What the reader takes of a query's answer (rows A1, A6 and A7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    /// The exit status alone: `pkg-config --exists` prints nothing, and what a process prints for it
    /// is not read.
    Status,
    /// Exactly one word: the prefix variable's value or a module's version.
    Word,
    /// Exactly one word that opens with a slash: the value of a variable that names a directory
    /// which a holder opens.
    Directory,
    /// Any count of words: compile flags, libraries or search paths.
    Words,
}

/// One query: the arguments `pkg-config` starts with, and what its answer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Query {
    pub words: &'static [&'static str],
    pub holds: Holds,
}

const fn query(words: &'static [&'static str], holds: Holds) -> Query {
    Query { words, holds }
}

/// The queries the build asks of the install, in the order `metadata::answers` takes what each gave:
/// libdpdk's library directory, include root and prefix, the compile flags, SPDK's and libdpdk's static
/// libraries, and the library search paths of the two SPDK modules. The prefix stays a word of any
/// first byte: `select::record_directory` gives a relative prefix no record's directory.
pub static BUILD: [Query; 8] = [
    query(&["--variable=libdir", "libdpdk"], Holds::Directory),
    query(&["--variable=includedir", "libdpdk"], Holds::Directory),
    query(&["--variable=prefix", "libdpdk"], Holds::Word),
    query(
        &["--cflags", "libdpdk", "spdk_nvme", "spdk_env_dpdk"],
        Holds::Words,
    ),
    query(
        &[
            "--static",
            "--libs",
            "spdk_nvme",
            "spdk_env_dpdk",
            "spdk_syslibs",
        ],
        Holds::Words,
    ),
    query(&["--static", "--libs", "libdpdk"], Holds::Words),
    query(&["--libs-only-L", "spdk_nvme"], Holds::Words),
    query(&["--libs-only-L", "spdk_env_dpdk"], Holds::Words),
];

/// The two queries the lane script asks beside those of [`BUILD`]: whether libdpdk's metadata stands,
/// and the DPDK release it states.
pub static LANE: [Query; 2] = [
    query(&["--print-errors", "--exists", "libdpdk"], Holds::Status),
    query(&["--modversion", "libdpdk"], Holds::Word),
];

/// Whether `byte` may stand in a word (row A4).
pub const fn word_byte(byte: u8) -> bool {
    matches!(byte, 0x21..=0x7e) && byte != b'\\'
}

/// The query of [`BUILD`] and [`LANE`] whose arguments are `words`.
///
/// # Errors
///
/// The refusal of arguments that are no query of the two lists (row A1).
pub fn listed<S: AsRef<OsStr>>(words: &[S]) -> Result<&'static Query, String> {
    let asked = |query: &&Query| {
        let listed = query.words.iter().map(OsStr::new);
        listed.eq(words.iter().map(AsRef::as_ref))
    };
    let found = BUILD.iter().chain(&LANE).find(asked);
    found.ok_or_else(|| refusal(words, "A1", "is no query of the reader"))
}

/// The one line of a refusal: `pkg-config` with the query's arguments `words`, each with its bytes
/// escaped, so that an argument that holds a line feed stays on the line, `what` the query or its
/// answer held, and the row of the module's table that it does not meet.
fn refusal<S: AsRef<OsStr>>(words: &[S], row: &str, what: &str) -> String {
    let shown = |word: &S| word.as_ref().as_encoded_bytes().escape_ascii().to_string();
    let words: Vec<String> = words.iter().map(shown).collect();
    std::format!(
        "pkg-config {} {what} (row {row} of the table of an answer in \
         crates/kestrike-tools/src/tools/native_install/reader.rs)",
        words.join(" ")
    )
}

/// Starts each of `queries` side by side over the metadata directories `path` names, and gives what
/// each answered, in their order: its words, or the refusal of the first row it does not meet.
pub fn asked<const N: usize>(
    path: &OsStr,
    queries: &[Query; N],
) -> [Result<Vec<String>, String>; N] {
    queries
        .each_ref()
        .map(|query| (query, started(path, query)))
        .map(|(query, child)| answered(query, child))
}

/// Starts `pkg-config` on `query`, restricted to the metadata directories `path` names. The standard
/// output of a query that answers by its status alone goes nowhere.
///
/// The process starts in an emptied environment: the caller's `PATH`, by which the program is found,
/// and the two search path variables. pkgconf leaves a flag out of an answer where it names a
/// directory of `CPATH`, `C_INCLUDE_PATH` or `LIBRARY_PATH`, and reads a sysroot and a value for each
/// variable of a module from variables of its own names; the build names none of them to Cargo, so no
/// variable of the caller reaches the process but its `PATH`.
fn started(path: &OsStr, query: &Query) -> io::Result<Child> {
    let answer = match query.holds {
        Holds::Status => Stdio::null(),
        Holds::Word | Holds::Directory | Holds::Words => Stdio::piped(),
    };
    Command::new("pkg-config")
        .args(query.words)
        .env_clear()
        .envs(env::var_os("PATH").map(|found| ("PATH", found)))
        .env("PKG_CONFIG_PATH", path)
        .env("PKG_CONFIG_LIBDIR", path)
        .stdout(answer)
        .stderr(Stdio::piped())
        .spawn()
}

/// At most [`ANSWER_BYTES_MAX`] bytes of `pipe` and one more, which tells a longer text from one of the
/// bound's bytes. The pipe is closed behind the read: a process that writes on meets the closed pipe at
/// its next write, which ends it under the signal's default action, and the reader waits for the
/// process's end whatever it does.
fn bounded(pipe: impl io::Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut within = pipe.take(ANSWER_BYTES_MAX as u64 + 1);
    within.read_to_end(&mut bytes).map(|_| bytes)
}

/// The words that `child`, a start of `query`, answered, or its refusal. Both of the process's streams
/// are read at once and each to the bound, so a process that fills one of them is not waited on at the
/// other, and what it said on standard error stands in the refusal of its exit status.
fn answered(query: &Query, child: io::Result<Child>) -> Result<Vec<String>, String> {
    let unread = |error: io::Error| {
        let what = std::format!("gave no answer: {error}");
        refusal(query.words, "A1", &what)
    };
    let mut child = child.map_err(unread)?;
    let reader = child.stderr.take();
    let reader = reader.map(|pipe| thread::spawn(move || bounded(pipe)));
    let printed = child.stdout.take().map(bounded).transpose();
    let printed = printed.map_err(unread)?.unwrap_or_default();
    let said = reader.and_then(|reader| reader.join().ok()?.ok());
    let status = child.wait().map_err(unread)?;
    checked(query, status.code(), &said.unwrap_or_default(), &printed)
}

/// The one check of an answer: the words of `printed`, what the process of `query` wrote to standard
/// output, where the answer stands inside the table's form, and otherwise a refusal that names the query
/// and the first row the answer does not meet. `code` is the process's exit status, `None` where a signal
/// ended it, and `said` what it wrote to standard error, which stands behind the refusal of a status
/// other than 0, on the refusal's one line. The bound is judged first, on the answer of a query whose
/// answer is read and, for a process
/// that did not exit 0, on what it wrote to standard error: a process that a closed pipe ended wrote
/// more than the bound to that stream, and its refusal names the stream in the place of the signal.
pub fn checked(
    query: &Query,
    code: Option<i32>,
    said: &[u8],
    printed: &[u8],
) -> Result<Vec<String>, String> {
    let refused = |row: &str, what: &str| Err(refusal(query.words, row, what));
    if query.holds != Holds::Status && printed.len() > ANSWER_BYTES_MAX {
        let what = std::format!("answered more than {ANSWER_BYTES_MAX} bytes");
        return refused("A2", &what);
    }
    if code != Some(0) {
        if said.len() > ANSWER_BYTES_MAX {
            let what = std::format!(
                "wrote more than {ANSWER_BYTES_MAX} bytes to standard error, which the reader closes \
                 at that bound, and did not exit 0"
            );
            return refused("A2", &what);
        }
        let ended = |code| std::format!("ended with status {code}");
        let what = code.map_or_else(|| "was ended by a signal".into(), ended);
        let said = String::from_utf8_lossy(said);
        let said: Vec<&str> = said.split_whitespace().collect();
        let told = if said.is_empty() { "" } else { ": " };
        return Err(refusal(query.words, "A1", &what) + told + &said.join(" "));
    }
    let line = match (query.holds, printed) {
        (Holds::Status, _) => return Ok(Vec::new()),
        (_, [line @ .., b'\n']) => line,
        _ => return refused("A3", "answered no line feed as its last byte"),
    };
    if let Some(at) = line
        .iter()
        .position(|byte| *byte != b' ' && !word_byte(*byte))
    {
        let what = std::format!(
            "answered the byte 0x{:02x} at offset {at}, which is neither a space nor a byte of a \
             word, 0x21 to 0x7e without the backslash",
            line[at]
        );
        return refused("A4", &what);
    }
    let words: Vec<String> = line
        .split(|byte| *byte == b' ')
        .filter(|word| !word.is_empty())
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    if matches!(query.holds, Holds::Word | Holds::Directory) && words.len() != 1 {
        let what = std::format!(
            "answered {} words where the query has one value",
            words.len()
        );
        return refused("A6", &what);
    }
    let relative = |word: &&String| query.holds == Holds::Directory && !word.starts_with('/');
    if let Some(word) = words.first().filter(relative) {
        let what = std::format!(
            "answered the word `{word}`, which opens with no slash where the query has a directory"
        );
        return refused("A7", &what);
    }
    Ok(words)
}
