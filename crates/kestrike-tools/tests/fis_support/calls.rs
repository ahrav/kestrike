//! [`Calls`], the plane's AWS calls: each call takes its reply, in order, from the list a case gives,
//! and is logged with its words and its limit. A reply names the whole request it answers, byte for
//! byte, and a call whose words differ stops the case before the reply is taken. A reply of JSON
//! `null` is no reply. A call under an armed record with a
//! signal stored raises before it is logged, as a call raises before its child starts. A call whose
//! words hold a NUL byte starts no child and gives no reply, as a real start fails on such an
//! argument.
//!
//! A reply takes the time the case sets for it on the plane's clock. When `reply.takes >= limit`,
//! the call returns `Ok(None)`: it takes its limit and then the reply's teardown, the time
//! a cut child takes to be stopped and reaped, zero unless a case sets it; a call the record
//! interrupts also takes the teardown, where the record lets it pass.
//! A cut call uses an unarmed record during teardown and reads the caller's record only if teardown
//! and the preceding wait both succeed.
//!
//! A call whose limit passes [`BOUND`] panics after the record's read and before the call is logged.
//!
//! A word of a reply's request that is [`ANY`] matches any word of the call, so a case answers a
//! request that carries a word the run draws at random, and reads the word from the call's record.
//!
//! Where a case names a watched path, each call's record keeps the bytes that stood at that path when
//! the call came, before its reply's time passes, so a case reads what a file held at a call.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::Duration;

use kestrike_tools::host_stop::{Delivered, Interrupted, Record};
use kestrike_tools::json::Value;

use super::clock::Clock;

/// The request word that matches any word: it holds a NUL byte, which no call's word can hold where
/// a reply is taken.
pub(crate) const ANY: &str = "\0any";

/// The maximum `limit` a seam call accepts.
const BOUND: Duration = Duration::from_millis(2_147_483_647);

/// One reply: the words of the request it answers, its value, or none for a call that ended without
/// one, and the time it takes.
pub(crate) struct Reply {
    pub(crate) request: Vec<OsString>,
    pub(crate) value: Option<Value>,
    pub(crate) takes: Duration,
    pub(crate) teardown: Duration,
}

impl Reply {
    /// A reply to the call of `words`, the region `r-1` and JSON output appended, as a phase ends
    /// each call.
    pub(crate) fn to(words: &[&str], value: Option<Value>, takes: Duration) -> Self {
        let mut request: Vec<OsString> = words.iter().map(OsString::from).collect();
        request.extend(["--region", "r-1", "--output", "json"].map(OsString::from));
        Self {
            request,
            value,
            takes,
            teardown: Duration::ZERO,
        }
    }

    /// The reply with `teardown` as the time its cut child takes to be stopped and reaped.
    pub(crate) fn torn_down_in(self, teardown: Duration) -> Self {
        Self { teardown, ..self }
    }
}

/// One call the plane received: its words, its limit, and the bytes at the watched path when it came,
/// none where no file stood there or no path is watched.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Called {
    pub(crate) words: Vec<OsString>,
    pub(crate) limit: Duration,
    pub(crate) seen: Option<Vec<u8>>,
    /// The clock's time when the call came, in nanoseconds.
    pub(crate) at: u64,
}

/// The replies still to give and the calls received.
#[derive(Default)]
pub(crate) struct Calls {
    replies: VecDeque<Reply>,
    pub(crate) log: Vec<Called>,
    pub(crate) watched: Option<PathBuf>,
}

impl Calls {
    pub(crate) fn new(replies: Vec<Reply>) -> Self {
        Self {
            replies: replies.into(),
            log: Vec::new(),
            watched: None,
        }
    }

    /// The count of replies no call took.
    pub(crate) fn left(&self) -> usize {
        self.replies.len()
    }

    /// Adds `replies` behind the replies still to give, for the calls of a later phase.
    pub(crate) fn then(&mut self, replies: Vec<Reply>) {
        self.replies.extend(replies);
    }

    /// Answers one call of `words` within `limit` on `clock`.
    ///
    /// # Errors
    ///
    /// The signal the record raised before the call or while its time passed.
    ///
    /// # Panics
    ///
    /// The call panics if `limit` exceeds [`BOUND`], the reply sequence is exhausted, or the next
    /// reply answers a different request.
    pub(crate) fn call(
        &mut self,
        clock: &Clock,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        record.read()?;
        assert!(
            limit <= BOUND,
            "the call's limit of {limit:?} stands within the seam's bound of {BOUND:?}"
        );
        let seen = self
            .watched
            .as_ref()
            .and_then(|path| match std::fs::read(path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => panic!("the watched {} reads: {error}", path.display()),
            });
        self.log.push(Called {
            words: words.to_vec(),
            limit,
            seen,
            at: clock.now(),
        });
        if words.iter().any(|word| word.as_bytes().contains(&0)) {
            return Ok(None);
        }
        let expected = &self
            .replies
            .front()
            .unwrap_or_else(|| panic!("the plane holds a reply for the call {words:?}"))
            .request;
        let matched = words.len() == expected.len()
            && words
                .iter()
                .zip(expected)
                .all(|(word, expected)| expected == ANY || word == expected);
        assert!(
            matched,
            "the reply answers the call's request: {words:?} against {expected:?}"
        );
        let reply = self.replies.pop_front().expect("the matched reply stands");
        let cut = reply.takes >= limit;
        let waited = clock.pass(record, if cut { limit } else { reply.takes });
        if cut || waited.is_err() {
            if reply.takes > limit || waited.is_err() {
                let quiet = Delivered::new();
                let mut unarmed = Record::new(&quiet);
                clock.pass(&mut unarmed, reply.teardown)?;
            }
            waited?;
            record.read()?;
            return Ok(None);
        }
        Ok(reply.value.filter(|value| *value != Value::Null))
    }
}
