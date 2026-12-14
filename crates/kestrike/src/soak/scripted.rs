//! [`Scripted`] consumes the calling thread's fault on the first matching `write` or `raise`, before the wrapped
//! operation runs.

use std::cell::Cell;
use std::io;

use crate::failover::records::Namespace;
use crate::storage::store::{
    Item, Key, Outcome, Refusal, Store, Unavailable, Version, Watermark, WatermarkLog, Write,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The store answers the write as not committed, with its condition failed, and commits nothing.
    WriteRefused,
    /// The store commits the write and answers that its outcome is unknown.
    WriteUnanswered,
    /// The store commits the write and answers with the first version, which the client's watermark is past.
    WriteRegresses,
    WriteUnwinds,
    RaiseUnwinds,
    RaiseFails,
}

thread_local! {
    pub(crate) static FAULT: Cell<Option<Fault>> = const { Cell::new(None) };
}

fn taken(fault: Fault) -> bool {
    FAULT.with(|scripted| match scripted.get() {
        Some(held) if held == fault => scripted.take().is_some(),
        _ => false,
    })
}

pub(super) struct Scripted<T>(pub(super) T);

impl<S: Store> Store for Scripted<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if taken(Fault::WriteRefused) {
            return Outcome::NotCommitted(Refusal::Condition);
        }
        if taken(Fault::WriteUnanswered) {
            let _ = self.0.write(key, write);
            return Outcome::Unknown;
        }
        if taken(Fault::WriteRegresses) {
            let _ = self.0.write(key, write);
            return Outcome::Committed(Version::FIRST);
        }
        if taken(Fault::WriteUnwinds) {
            std::panic::resume_unwind(Box::new("the scripted store write unwinds"));
        }
        self.0.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.0.namespace()
    }
}

impl<L: WatermarkLog> WatermarkLog for Scripted<L> {
    fn load(&self) -> io::Result<Watermark> {
        self.0.load()
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        self.0.record(mark)
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        if taken(Fault::RaiseUnwinds) {
            std::panic::resume_unwind(Box::new("the scripted watermark raise unwinds"));
        }
        if taken(Fault::RaiseFails) {
            return Err(io::Error::other("the scripted watermark raise fails"));
        }
        self.0.raise(mark, keys)
    }

    fn reload(&mut self) -> io::Result<Watermark> {
        self.0.reload()
    }
}
