//! [`Failure`], the reason a push ends before its checks start, and the texts the hook's failures write: a
//! commit's twelve-code-point prefix, a path as a failure line shows it, and a text as a Git argument.

use std::ffi::OsString;
use std::fmt;

use crate::git::GitError;
use crate::text::Text;

/// The reason a push ends before its checks start.
#[derive(Debug)]
pub enum Failure {
    /// A ref line without exactly four fields, or whose local or remote field is no full object id of 40
    /// or 64 hexadecimal digits; `Display` writes `malformed ref line: ` and its `repr`.
    Malformed(Text),
    /// A failed Git read; `Display` writes the read's own text.
    Git(GitError),
    /// Git returned an unrecognized tree entry or raw diff record, listed a path outside the requested
    /// set that lies below no path of it, or a requested path twice, or answered `git merge-base`, with a
    /// commit or no shared history,
    /// for a ref name outside the plan's ref listing.
    Form(String),
    /// A ref line whose sent commits the plan cannot bound, that takes the push's sent commits past
    /// [`super::SENT_LIMIT`], or whose remote commit this clone lacks at a tip without the chaos
    /// ledger; `Display` writes the sentence, which names the line's tip.
    Refused(String),
    /// The plan's probe reported a recorded signal once a Git read returned; the field is the push's exit
    /// code, and `Display` writes `cancelled with exit <code>`.
    Cancelled(u8),
}

impl From<GitError> for Failure {
    fn from(error: GitError) -> Self {
        Self::Git(error)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(line) => write!(f, "malformed ref line: {}", line.repr()),
            Self::Git(error) => error.fmt(f),
            Self::Form(text) | Self::Refused(text) => f.write_str(text),
            Self::Cancelled(code) => write!(f, "cancelled with exit {code}"),
        }
    }
}

impl std::error::Error for Failure {}

pub(super) fn form(command: &str, commit: &Text, line: &str) -> Failure {
    Failure::Form(format!(
        "git {command} at {}: the record {} has another form",
        short(commit),
        Text::from(line).repr()
    ))
}

/// `argument` is `text` as a Git argument. The texts the plan passes to Git are read from bytes or from
/// Git's UTF-8 output, so each encodes as bytes.
pub(crate) fn argument(text: &Text) -> OsString {
    text.to_os()
        .expect("a text read from bytes encodes as those bytes")
}

/// `short` writes the first twelve code points of `commit`.
pub(crate) fn short(commit: &Text) -> String {
    Text::from_code_points(commit.code_points().take(12))
        .expect("a prefix of a text holds its code points")
        .to_string()
}

/// `shown` writes `path` as it is when it is printable, else as its `repr`.
pub(super) fn shown(path: &str) -> String {
    let text = Text::from(path);
    if text.is_printable() {
        path.to_owned()
    } else {
        text.repr()
    }
}
