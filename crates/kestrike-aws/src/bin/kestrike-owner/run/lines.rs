//! The line handoffs of a run: the one in front of standard output, which takes the incarnation's open
//! line, the one in front of standard error, which takes its recovery line, its clock line, the line of
//! its connect's wait, the lines of each reset log its port's driver writes and the run's own last lines,
//! and the one of the registrant lines, which writes to standard output behind the opens.
//!
//! The incarnation function writes on the owner's thread and returns nothing of a writer's answer, so each
//! descriptor stands behind a handoff that takes a line whole or refuses it without a wait, and the run reads
//! the handoffs' tallies at its end, each behind its handoff's own end: an end whose lines were not all
//! taken and written whole says so by one line on standard error and, but for the three ends that keep
//! their own ([`written`]), by its status. The three signals a
//! write to a descriptor can be answered with are ignored for the process ahead of every lab word, by the
//! binary's entry, so a refused write fails as a write on every thread.
//!
//! REGISTRANT-BEHIND: an accepted open's registrant line is the program's to send, and it goes by a channel
//! of its own, so the writer of the opens is offered an open's line and nothing else. The run's `opened`
//! offers the line to the third handoff, which has its own queue, its own thread and its own duplicate of
//! standard output ([`Behind`]). That thread writes a line only once the opens' handoff holds nothing
//! unwritten, within [`DRAIN`], and only to a pipe, which takes a line of [`LINE_BYTES`] or fewer whole or
//! not at all; where standard output is a file, a terminal or closed, and behind the bound, it turns the
//! line down with nothing written. So no byte of a registrant line stands between the bytes of an open's
//! line, and none joins an open's text. The line is sent by best effort: one that was not written whole is
//! named on standard error at the run's end and read into no status, and the run's end gives the third
//! handoff what the opens' handoff left of its bound. Both lines go through one pipe to one reader: a
//! reader that has read nothing until the pipe is full finds a few hundred of its bytes taken by a
//! registrant line, and the opens then wait in their own queue.
//!
//! A panic writes nothing either. The incarnation function contains a panic of the owner's thread and goes
//! on to its teardown and its caller's stop, and the process's panic hook runs on that thread first: the
//! default hook writes to standard error there, a write that can wait on a reader while the thread holds a
//! device. So the process's own run sets a hook that keeps the first panic's text in memory
//! ([`quiet_panics`]), cut to a bound a handoff takes whole, and the text is written where a line of the
//! run is: by the run's end, through standard error's handoff, and in the line of a kept process.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::FileTypeExt;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use kestrike::host::duties::{NamedVersion, PassEnd};
use kestrike::native::{Drained, Handoff, Tally};
use kestrike::storage::RunBounds;

use super::exits::End;

/// Lines a handoff holds at a time. An incarnation offers one open line, one recovery line, one clock
/// line and one line of its connect's wait, each recovery of its port the lines of its driver's reset log,
/// and a run a few lines of its own.
pub(super) const LINES: usize = 16;
/// The longest line a handoff takes, in bytes: a pipe takes a line of this length whole or not at all.
const LINE_BYTES: usize = 4096;
/// How long a run's end waits for the two drain threads to write what they hold.
pub(crate) const DRAIN: Duration = Duration::from_secs(2);

/// The handoffs of one run.
pub(crate) struct Lines {
    /// The standard-output handoff takes the open lines and the checkpoint lines.
    pub(crate) out: Handoff,
    /// In front of standard error: the recovery line, the clock line, the line of the connect's wait, the
    /// port's reset logs and the run's own lines.
    pub(crate) err: Handoff,
    /// The handoff of the registrant lines (REGISTRANT-BEHIND), or the error of its drain thread's start:
    /// a run with no such thread offers no registrant line and says so at its end.
    pub(crate) registrants: Result<Handoff, String>,
    /// How long the run's end waits for each of the two drain threads to write what it holds: [`DRAIN`] of
    /// every run of the process's own.
    pub(crate) drain: Duration,
}

/// The sink of the registrant lines' handoff (REGISTRANT-BEHIND): a duplicate of standard output where that
/// descriptor is a pipe, behind the opens' handoff. A `write` carries one line. With no pipe, and where the
/// opens' handoff still holds an unwritten line at the bound, it answers an error with nothing written;
/// otherwise it makes one `write` to the pipe, which takes the line whole or answers an error with nothing
/// written.
struct Behind {
    pipe: Option<File>,
    opens: Drained,
    bound: Duration,
}

impl Write for Behind {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let Some(pipe) = self.pipe.as_mut() else {
            return Err(io::Error::other("standard output is no pipe"));
        };
        if !self.opens.within(self.bound) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        pipe.write(line)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Lines {
    /// The handoffs over `out` and `err`, each with a drain thread of its own, and the registrant lines'
    /// handoff over no pipe, which turns each line down.
    ///
    /// # Errors
    ///
    /// The error of a drain thread that could not start.
    #[cfg(test)]
    pub(crate) fn over(
        out: impl Write + Send + 'static,
        err: impl Write + Send + 'static,
        writers: usize,
    ) -> io::Result<Self> {
        Self::piped(out, err, (None, DRAIN), writers)
    }

    /// [`Lines::over`] with the registrant lines' handoff over `pipe`, a descriptor of the stream that `out`
    /// writes to where that stream is a pipe, and `None` otherwise; its thread waits at most `behind` for
    /// the opens' handoff ahead of each line.
    ///
    /// # Errors
    ///
    /// The error of a drain thread of `out` or `err` that could not start. A drain thread of the registrant
    /// lines that could not start fails no run: its error is kept for the run's end.
    pub(crate) fn piped(
        out: impl Write + Send + 'static,
        err: impl Write + Send + 'static,
        (pipe, behind): (Option<File>, Duration),
        writers: usize,
    ) -> io::Result<Self> {
        let lines = LINES.saturating_mul(writers);
        let out = Handoff::over(out, "owner-open-lines", lines, LINE_BYTES)?;
        let sink = Behind {
            pipe,
            opens: out.drained(),
            bound: behind,
        };
        let registrants = Handoff::over(sink, "owner-registrant-lines", lines, LINE_BYTES);
        Ok(Self {
            out,
            err: Handoff::over(err, "owner-lines", lines, LINE_BYTES)?,
            registrants: registrants.map_err(|error| error.to_string()),
            drain: DRAIN,
        })
    }

    /// The handoffs over duplicates of the process's standard output and standard error, which the drain
    /// threads own: no line a handoff takes is written under a lock of the process's standard streams. The
    /// registrant lines' handoff holds a third duplicate, of standard output, where that descriptor is a
    /// pipe. The
    /// lines of a run that ends ahead of its handoffs, the usage text, the cause of a kept process and the
    /// text of a panic that passed every boundary of the run go to the process's standard error itself,
    /// each under that stream's lock for its own write.
    ///
    /// # Errors
    ///
    /// The error of a descriptor that could not be duplicated, or of a drain thread that could not start.
    pub(crate) fn standard(writers: usize) -> io::Result<Self> {
        let out = io::stdout().as_fd().try_clone_to_owned()?;
        let err = io::stderr().as_fd().try_clone_to_owned()?;
        let pipe = out.try_clone().ok().map(File::from).filter(is_pipe);
        Self::piped(File::from(out), File::from(err), (pipe, DRAIN), writers)
    }

    /// The handoff of the registrant lines, where its drain thread started.
    pub(crate) fn registrants(&self) -> Option<&Handoff> {
        self.registrants.as_ref().ok()
    }

    /// Offers `line` to the handoff in front of standard error as one of the run's own lines. A line the
    /// handoff refuses is counted there and offered no second time.
    pub(crate) fn say(&self, line: impl std::fmt::Display) {
        said(&self.err, line);
    }

    /// Ends the handoffs, standard output's first, each behind a wait of at most `drain` for its drain
    /// thread, and returns the tallies of standard output and of standard error. Standard output's tally is
    /// its last, read behind its drain's end or its bound. Where it is not whole, or standard error's handoff
    /// has refused or failed a line so far, one line that says so is offered to standard error's handoff:
    /// it names standard output's last tally, then standard error's as it stood. Standard error's tally is
    /// read once that handoff holds no unwritten line, or at the bound.
    ///
    /// The registrant lines' handoff ends between the two, behind a wait of what standard output's end
    /// left of `drain`, so the end waits no longer for it. Where a registrant line was not written whole, or
    /// that handoff's thread did not start, one line that says so is offered to standard error's handoff
    /// behind the read of that handoff's tally, and the handoff then ends behind what that read's wait
    /// left of `drain`. So neither the registrant lines' tally nor this line's own fate is read into the
    /// tallies returned, and a registrant line changes no status.
    pub(crate) fn finish(self) -> (Tally, Tally) {
        let Self {
            out,
            err,
            registrants,
            drain,
        } = self;
        let began = Instant::now();
        let out = out.finish(drain);
        let left = drain.saturating_sub(began.elapsed());
        let unsent = match registrants.map(|registrants| registrants.finish(left)) {
            Ok(sent) if sent.whole() => None,
            Ok(sent) => Some(format!("a registrant line was not written whole: {sent:?}")),
            Err(error) => Some(format!(
                "no registrant line is written: its drain thread did not start: {error}"
            )),
        };
        let so_far = err.tally();
        if !out.whole() || so_far.refused + so_far.failed > 0 {
            let unwritten = format!(
                "a line was not written whole: standard output {out:?}, standard error {so_far:?}"
            );
            said(&err, unwritten);
        }
        let began = Instant::now();
        let _ = err.drained().within(drain);
        let read = err.tally();
        if let Some(unsent) = unsent {
            said(&err, unsent);
        }
        let _ = err.finish(drain.saturating_sub(began.elapsed()));
        (out, read)
    }
}

/// Whether `descriptor` is a pipe, by its file type.
fn is_pipe(descriptor: &File) -> bool {
    let kind = descriptor.metadata().map(|entry| entry.file_type());
    kind.is_ok_and(|kind| kind.is_fifo())
}

/// The first panic of the process behind [`quiet_panics`]: its place and message, as one line.
static PANICKED: OnceLock<String> = OnceLock::new();

/// The longest text of a panic the process keeps, in bytes: a quarter of the longest line a handoff takes,
/// so a line that holds it is taken whole.
const PANIC_BYTES: usize = LINE_BYTES / 4;

/// A panic's text as the one line the run names it by: `text` is the hook's information as it prints, the
/// place and then the message, on lines of their own. A text longer than [`PANIC_BYTES`] is cut at the
/// last character's boundary inside them, and the line says that it is cut.
pub(crate) fn panicked(text: &str) -> String {
    let words: Vec<&str> = text.lines().map(str::trim).collect();
    let whole = words.join(" ");
    let mut end = whole.len().min(PANIC_BYTES);
    while !whole.is_char_boundary(end) {
        end -= 1;
    }
    let cut = match end < whole.len() {
        true => format!(" (cut at {PANIC_BYTES} bytes)"),
        false => String::new(),
    };
    format!("a panic stood: {}{cut}", &whole[..end])
}

/// Sets the process's panic hook to one that writes to no descriptor and keeps the first panic's place and
/// message in memory, of whichever thread. The hook is the process's own: the process's run sets it, and
/// no case of a test process that runs other cases does, since such cases share one hook.
pub(crate) fn quiet_panics() {
    std::panic::set_hook(Box::new(|information| {
        let _ = PANICKED.set(panicked(&information.to_string()));
    }));
}

/// The text of the first panic the process's hook kept, where it kept one.
pub(crate) fn kept_panic() -> Option<&'static str> {
    PANICKED.get().map(String::as_str)
}

/// Offers `line` to `err`, the handoff in front of standard error, as one of the run's own lines.
pub(super) fn said(mut err: &Handoff, line: impl std::fmt::Display) {
    let _ = err.write(format!("kestrike-owner: run: {line}\n").as_bytes());
}

/// Offers `line` to `out` as one of the run's own lines and returns whether `out` took it.
pub(crate) fn offered(mut out: &Handoff, line: impl std::fmt::Display) -> bool {
    let line = format!("kestrike-owner: run: {line}\n");
    out.write(line.as_bytes()).is_ok()
}

/// The line of what an owner runs its volume under: the bounds read from that volume, the threads that check
/// bodies beside the owner's own, and the two rates its configuration states of the volume, `unstated` for one it
/// leaves out. An owner of a volume with no stated rate runs a small table, and this line shows it.
pub(crate) struct Under {
    pub(crate) bounds: RunBounds,
    pub(crate) checks: usize,
    pub(crate) operations: Option<u64>,
    pub(crate) bytes: Option<u64>,
}

impl std::fmt::Display for Under {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let stated =
            |rate: Option<u64>| rate.map_or("unstated".to_owned(), |rate| rate.to_string());
        write!(
            f,
            "shape={} body_check_threads={} volume_iops={} volume_bytes_per_sec={}",
            self.bounds,
            self.checks,
            stated(self.operations),
            stated(self.bytes)
        )
    }
}

/// What a tenure counted over its serving, for the one line behind its end. A record of a measured run takes
/// from it how often the owner read its records, how old its latest read grew, and which device reads and
/// fills no client can count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counted {
    /// The views of the shard and volume records that the duties submitted.
    pub(crate) views: u64,
    /// The greatest age, on the serving clock, of the latest view that named the tenure, from its submission.
    pub(crate) view_age_us: Option<u64>,
    /// The counts that the owner's shutdown read, `None` where it did not shut down.
    pub(crate) last: Option<Last>,
}

/// What the volume counted over the whole tenure, behind its last publication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Last {
    /// The reads the owner sends on its own behind a short GET.
    pub(crate) following_reads: u64,
    /// The read commands that took a record's last bytes from the engine's memory.
    pub(crate) kept_reads: u64,
    /// The published fills that the physical clock gave no durable deadline.
    pub(crate) undated_fills: u64,
    /// The times a PUT waited for the journal's room, ahead of its payload or ahead of its publication.
    pub(crate) journal_waits: u64,
    pub(crate) page_waits: u64,
}

pub(crate) fn kept_places((places, slots): (usize, usize), every: u64) -> String {
    let least = match places < slots {
        true => format!(", and an engine_bytes of {every} holds them for each"),
        false => String::new(),
    };
    format!(
        "the engine budget holds the last bytes of a record for {places} of the storage's {slots} slots{least}"
    )
}

impl Counted {
    /// Takes the count of views that stands and keeps the greatest age.
    pub(crate) fn take(&mut self, views: u64, view_age_us: Option<u64>) {
        self.views = views;
        self.view_age_us = self.view_age_us.max(view_age_us);
    }
}

impl std::fmt::Display for Counted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let said = |count: Option<u64>| count.map_or("none".to_owned(), |count| count.to_string());
        let last = |count: fn(Last) -> u64| said(self.last.map(count));
        write!(
            f,
            "tenure: views={} view_age_most_us={} following_reads={} kept_reads={} undated_fills={} journal_waits={} page_waits={}",
            self.views,
            said(self.view_age_us),
            last(|last| last.following_reads),
            last(|last| last.kept_reads),
            last(|last| last.undated_fills),
            last(|last| last.journal_waits),
            last(|last| last.page_waits)
        )
    }
}

/// If `out.write` fails, `told` stays unchanged, so a later call with the same `named` and `told` retries the line.
pub(crate) fn tell(out: &Handoff, told: &mut Option<NamedVersion>, named: Option<NamedVersion>) {
    let changed = |named: &NamedVersion| told.is_none_or(|told| !told.covers(named));
    if let Some(named) = named.filter(changed)
        && offered(out, named)
    {
        *told = Some(named);
    }
}

/// Offers each of `ends` that ended behind the pass `told` as one of the run's own lines, once. `told` is the `capture`
/// of the last one offered.
pub(crate) fn tell_passes(
    err: &Handoff,
    told: &mut Option<u32>,
    ends: impl IntoIterator<Item = PassEnd>,
) {
    for end in ends {
        if told.is_none_or(|told| told < end.capture) {
            *told = Some(end.capture);
            said(err, end);
        }
    }
}

/// The end of a run that ended `end` and whose handoffs counted `tallies` at its end: the one rule for the
/// status behind an unwritten line. Three ends keep their own status whatever the tallies read: a start
/// that ended short and a mark of the boot opened nothing, and the end of a store cycle tells its starter
/// to reset. Every other end is [`End::Unwritten`] where a line was refused, failed or was left unwritten,
/// and `end` otherwise.
pub(crate) fn written(end: End, (out, err): (Tally, Tally)) -> End {
    match end {
        End::Failed | End::Marked | End::Cycle => end,
        _ if out.whole() && err.whole() => end,
        _ => End::Unwritten,
    }
}
