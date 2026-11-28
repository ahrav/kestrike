//! [`Calls`], the plane's AWS calls: each call takes its reply, in order, from the list a case gives,
//! and is logged with its words and its limit. A reply names the whole request it answers, and a call
//! whose words differ stops the case before the reply is taken. A call under an armed record with a
//! signal stored raises before it is logged, as a call raises before its child starts. A call whose
//! words hold a NUL byte starts no child and gives no reply, as a real start fails on such an
//! argument.
//!
//! A reply takes the time the case sets for it on the plane's clock. A reply that takes longer than
//! its call's limit is no reply, and the call takes its limit and no time to reap the child.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::time::Duration;

use kestrike_tools::host_stop::{Interrupted, Record};
use kestrike_tools::json::Value;

use super::clock::Clock;

/// One reply: the words of the request it answers, its value, or none for a call that ended without
/// one, and the time it takes.
pub(crate) struct Reply {
    pub(crate) request: Vec<String>,
    pub(crate) value: Option<Value>,
    pub(crate) takes: Duration,
}

impl Reply {
    /// A reply to the call of `words`, the region `r-1` and JSON output appended, as a phase ends
    /// each call.
    pub(crate) fn to(words: &[&str], value: Option<Value>, takes: Duration) -> Self {
        let mut request: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        request.extend(["--region", "r-1", "--output", "json"].map(str::to_owned));
        Self {
            request,
            value,
            takes,
        }
    }
}

/// One call the plane received: its words and its limit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Called {
    pub(crate) words: Vec<String>,
    pub(crate) limit: Duration,
}

/// The replies still to give and the calls received.
#[derive(Default)]
pub(crate) struct Calls {
    replies: VecDeque<Reply>,
    pub(crate) log: Vec<Called>,
}

impl Calls {
    pub(crate) fn new(replies: Vec<Reply>) -> Self {
        Self {
            replies: replies.into(),
            log: Vec::new(),
        }
    }

    /// The count of replies no call took.
    pub(crate) fn left(&self) -> usize {
        self.replies.len()
    }

    /// Answers one call of `words` within `limit` on `clock`.
    ///
    /// # Errors
    ///
    /// The signal the record raised before the call or while its time passed.
    pub(crate) fn call(
        &mut self,
        clock: &Clock,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        record.read()?;
        let shown: Vec<String> = words
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        self.log.push(Called {
            words: shown.clone(),
            limit,
        });
        if words.iter().any(|word| word.as_bytes().contains(&0)) {
            return Ok(None);
        }
        let reply = self
            .replies
            .pop_front()
            .unwrap_or_else(|| panic!("the plane holds a reply for the call {shown:?}"));
        assert_eq!(shown, reply.request, "the reply answers the call's request");
        if reply.takes > limit {
            clock.pass(record, limit)?;
            return Ok(None);
        }
        clock.pass(record, reply.takes)?;
        Ok(reply.value)
    }
}
