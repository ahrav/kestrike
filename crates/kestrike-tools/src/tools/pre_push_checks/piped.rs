use std::ffi::OsStr;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;

use crate::selector::{Line, READ_BYTES, parse_summaries};
use crate::stream::{SLICE, writable};
use crate::text::Text;

use super::selected::{listed, plain};
use super::{Exit, STREAM_FAILED, cancel};

const NAMED_CASES: usize = 3;

/// `PASS` bounds the bytes one [`Piped::pass`] reads, so its caller reads the signal record
/// between passes.
const PASS: usize = 1 << 20;

/// `Kept` holds the parts of a row's output with a line [`parse_summaries`] reads, up to `bound`
/// bytes. A line feed ends a part; `failed` processes any trailing bytes as the final part.
/// [`parse_summaries`] passes over every line of a dropped part, so the kept parts give the
/// summaries of the whole output.
pub(super) struct Kept {
    bound: usize,
    parts: Text,
    open_line: Vec<u8>,
    case_started: bool,
    refusal: Option<String>,
}

impl Kept {
    pub(super) fn new(bound: usize) -> Self {
        Self {
            bound,
            parts: Text::new(),
            open_line: Vec::new(),
            case_started: false,
            refusal: None,
        }
    }

    /// The kept parts and the open line count against `bound`.
    pub(super) fn take(&mut self, bytes: &[u8]) {
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.refusal.is_some() {
                return;
            }
            let held = self.parts.as_bytes().len() + self.open_line.len();
            if held.saturating_add(part.len()) > self.bound {
                self.refuse(format!(
                    "its output holds more than {} bytes of test lines or in one line, so no \
                     failed case is named",
                    self.bound
                ));
                return;
            }
            self.open_line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                self.end_part();
            }
        }
    }

    fn refuse(&mut self, why: String) {
        (self.parts, self.open_line) = (Text::new(), Vec::new());
        self.refusal.get_or_insert(why);
    }

    fn end_part(&mut self) {
        let part = Text::from_os(OsStr::from_bytes(&self.open_line));
        self.open_line.clear();
        let mut read = false;
        for line in part.splitlines() {
            let line = line.strip();
            match line
                .to_str()
                .map(|line| Line::read(line, self.case_started))
            {
                Some(Line::Passed) => continue,
                Some(Line::Start(_)) => self.case_started = true,
                Some(Line::Header(_) | Line::Outcome(..) | Line::Summary) => {
                    self.case_started = false;
                }
                Some(Line::Verdict(_) | Line::Marker) | None => {}
            }
            read = true;
        }
        if read {
            self.parts.push_text(&part);
        }
    }

    pub(super) fn failed(mut self) -> String {
        self.end_part();
        if let Some(why) = self.refusal {
            return why;
        }
        let summaries = match parse_summaries(&self.parts) {
            Ok(summaries) => summaries,
            Err(error) => return format!("its output is no libtest report: {error}"),
        };
        let names: Vec<String> = summaries
            .iter()
            .flat_map(|(_, summary)| summary.failed_names())
            .map(|name| plain(name))
            .collect();
        if !names.is_empty() {
            format!("failed: {}", listed(&names, NAMED_CASES))
        } else if summaries.iter().all(|(_, summary)| summary.lines() == 0) {
            "its output holds no test summary".to_owned()
        } else {
            "its output names no failed case".to_owned()
        }
    }
}

/// `Piped` is the read end of a row's standard output. `sent` holds the first failed write to the
/// tool's standard output. After that error, [`Piped::pass`] continues draining the pipe into
/// `kept`.
pub(super) struct Piped {
    pipe: PipeReader,
    kept: Kept,
    sent: Result<(), Exit>,
}

impl Piped {
    /// The returned `PipeWriter` supplies the row's standard output.
    pub(super) fn new() -> io::Result<(Self, PipeWriter)> {
        let (pipe, writer) = io::pipe()?;
        let kept = Kept::new(usize::try_from(READ_BYTES).unwrap_or(usize::MAX));
        let sent = Ok(());
        Ok((Self { pipe, kept, sent }, writer))
    }

    pub(super) fn pass(&mut self) {
        let mut buffer = [0; 1 << 16];
        let mut taken = 0;
        while taken < PASS && readable(self.pipe.as_fd()) {
            let room = buffer.len().min(PASS - taken);
            match self.pipe.read(&mut buffer[..room]) {
                Ok(0) => return,
                Ok(count) => {
                    taken += count;
                    self.kept.take(&buffer[..count]);
                    self.sent = self.sent.and_then(|()| written(&buffer[..count]));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    self.kept
                        .refuse(format!("its output was not read: {error}"));
                    return;
                }
            }
        }
    }

    pub(super) fn sent(&self) -> Result<(), Exit> {
        self.sent
    }

    pub(super) fn failed(self) -> String {
        self.kept.failed()
    }
}

/// `readable` holds where a read of `pipe` returns at once: the pipe holds bytes or has no writer.
fn readable(pipe: BorrowedFd<'_>) -> bool {
    let mut polled = libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
    unsafe { libc::poll(&mut polled, 1, 0) > 0 }
}

fn written(bytes: &[u8]) -> Result<(), Exit> {
    let mut stdout = io::stdout().lock();
    for slice in bytes.chunks(SLICE) {
        writable(stdout.as_fd(), cancel::check)?;
        let flushed = stdout.write_all(slice).and_then(|()| stdout.flush());
        flushed.map_err(|_| STREAM_FAILED)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUND: usize = 1 << 20;

    fn kept(output: &[u8], bound: usize, step: usize) -> Kept {
        let mut kept = Kept::new(bound);
        for bytes in output.chunks(step) {
            kept.take(bytes);
        }
        kept
    }

    fn failed(output: &str) -> String {
        let whole = kept(output.as_bytes(), BOUND, output.len().max(1)).failed();
        let bytewise = kept(output.as_bytes(), BOUND, 1).failed();
        assert_eq!(whole, bytewise, "{output:?}");
        whole
    }

    const TWO: &str = "running 3 tests\ntest a ... FAILED\ntest b ... ok\ntest c ... FAILED\ntest result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";

    #[test]
    fn a_row_s_output_names_its_failed_cases_or_what_the_text_lacks() {
        assert_eq!(failed(TWO), "failed: a, c");
        let second = TWO.replace("test a", "test d").replace("test c", "test e");
        assert_eq!(
            failed(&format!("{TWO}\n{second}")),
            "failed: a, c, d and 1 more"
        );
        let slow = "\nrunning 4 tests\ntest a::quick ... ok\ntest a::slow has been running for over 60 seconds\n\
             test a::broken - should panic ... FAILED\ntest a::skipped ... ignored, needs a device\n\
             test a::slow ... ok\n\nfailures:\n\n---- a::broken stdout ----\nnote: test did not panic as expected\n\n\
             failures:\n    a::broken\n\ntest result: FAILED. 2 passed; 1 failed; 1 ignored; 0 measured; 3 filtered out; finished in 61.02s\n\n";
        assert_eq!(failed(slow), "failed: a::broken");
        assert_eq!(
            failed("test a ... FAILED"),
            "failed: a",
            "a name stands without a summary or a line feed"
        );
        assert_eq!(
            failed("running 1 test\n"),
            "its output holds no test summary"
        );
        assert_eq!(failed(""), "its output holds no test summary");
        let passed = "running 1 test\ntest b ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
        assert_eq!(failed(passed), "its output names no failed case");
        assert_eq!(
            failed("running 1 test\nKilled\n"),
            "its output is no libtest report: cancel or timeout marker: 'Killed'"
        );
        assert_eq!(failed("test a\u{7}b ... FAILED\n"), "failed: 'a\\x07b'");
    }

    #[test]
    fn the_kept_parts_give_the_summaries_of_the_whole_output() {
        let noise = "a line of a case's own output\n".repeat(64);
        let outputs = [
            format!("{noise}{TWO}{noise}"),
            format!("{noise}test a ... {noise}FAILED\n{noise}ok\ntest b ... {noise}ok\n"),
            format!(
                "{noise}     Running unittests src/lib.rs (target/debug/deps/tools-0a1b)\n{TWO}"
            ),
            format!(
                "progress\rtest a ... FAILED\r\n{noise}test b ... ok\u{2028}test c ... FAILED\n"
            ),
            format!("test a ... FAILED\n{noise}test result: FAILED. many failed\n{TWO}"),
            format!("{noise}test a ... FAILED\n{noise}Terminated\n{TWO}"),
        ];
        for output in &outputs {
            for step in [1, 7, output.len()] {
                let mut kept = kept(output.as_bytes(), BOUND, step);
                kept.end_part();
                assert!(kept.refusal.is_none(), "{output:?}");
                assert!(kept.parts.as_bytes().len() < output.len(), "{output:?}");
                assert_eq!(
                    parse_summaries(&kept.parts),
                    parse_summaries(&Text::from(output.as_str())),
                    "{step}: {output:?}"
                );
            }
        }
        let invalid = [b"test a ... FAILED\n\xff\n".as_slice(), TWO.as_bytes()].concat();
        let whole = parse_summaries(&Text::from_os(OsStr::from_bytes(&invalid)));
        assert!(whole.is_err(), "{whole:?}");
        let mut kept = kept(&invalid, BOUND, 5);
        kept.end_part();
        assert_eq!(parse_summaries(&kept.parts), whole);
    }

    #[test]
    fn the_bound_counts_the_kept_parts_and_the_open_line() {
        let bound = 2 * TWO.len();
        let over = format!(
            "its output holds more than {bound} bytes of test lines or in one line, so no failed \
             case is named"
        );
        let noise = "a line of a case's own output\n".repeat(16 * bound / 30);
        assert!(noise.len() > 15 * bound);
        let named = kept(format!("{noise}{TWO}{noise}").as_bytes(), bound, 4096);
        assert_eq!(named.failed(), "failed: a, c");
        let twice = kept(TWO.repeat(2).as_bytes(), bound, 4096);
        assert_eq!(twice.failed(), "failed: a, c, a and 1 more");
        let thrice = kept(TWO.repeat(3).as_bytes(), bound, 4096);
        assert_eq!(thrice.failed(), over);
        let unended = "x".repeat(bound + 1);
        assert_eq!(kept(unended.as_bytes(), bound, 4096).failed(), over);
        let at = "x".repeat(bound);
        assert_eq!(
            kept(at.as_bytes(), bound, 4096).failed(),
            "its output holds no test summary"
        );
    }
}
