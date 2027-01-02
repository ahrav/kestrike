//! Reads a saved table capture. Only a complete page chain containing at least one shard, all shared, passes.

mod capture;
mod record;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Write};
use std::path::Path;

use crate::measure::input::{Unfilled, bounded};
use crate::tools::chaos_validate_contract::closed_at_start;
use crate::verify_receipts::{Link, open_nowait};

pub const NAME: &str = "shard-reaches";
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ITEMS: usize = 100_000;

struct Stop(u8, String);

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Self(2, format!("standard output: {error}"))
    }
}

/// A refused output line stops further writes, but the reader still counts the reaches it finds.
struct Lines<'a> {
    out: &'a mut dyn Write,
    fault: Option<Stop>,
}

impl Lines<'_> {
    fn line(&mut self, args: fmt::Arguments<'_>) {
        if self.fault.is_none()
            && let Err(error) = writeln!(self.out, "{args}")
        {
            self.fault = Some(error.into());
        }
    }

    fn finish(self) -> Option<Stop> {
        self.fault
            .or_else(|| self.out.flush().err().map(Stop::from))
    }
}

fn report(args: &[OsString], out: &mut dyn Write) -> Result<(), Stop> {
    let [path] = args else {
        return Err(Stop(2, format!("usage: {NAME} FILE")));
    };
    let path = Path::new(path);
    let unread = |e| Stop(2, format!("cannot read {path:?}: {e}"));
    let file = open_nowait(path, Link::Followed).map_err(unread)?;
    let info = file.metadata().map_err(unread)?;
    if !info.is_file() {
        return Err(Stop(2, format!("not a regular capture file: {path:?}")));
    }
    let too_large = || Stop(14, format!("file exceeds {MAX_BYTES} bytes"));
    if info.len() > MAX_BYTES {
        return Err(too_large());
    }
    let bytes = bounded(file, MAX_BYTES).map_err(|fault| match fault {
        Unfilled::Unread(e) => unread(e),
        Unfilled::Longer => too_large(),
    })?;
    capture::judge(
        &bytes,
        Lines {
            out,
            fault: closed_at_start(1).then(|| Stop(2, "standard output is closed".into())),
        },
    )
}

/// Reads only the named capture and writes its rows to stdout. A refusal ends with one diagnostic on stderr.
pub fn run(_: &Path, args: &[OsString]) -> u8 {
    match report(args, &mut io::stdout().lock()) {
        Ok(()) => 0,
        Err(Stop(code, reason)) => {
            let _ = writeln!(io::stderr().lock(), "{NAME}: {reason}");
            code
        }
    }
}
