//! [`Judges`] consumes scripted hardware-judge answers in FIFO order. It logs each judgment that
//! passes the initial interruption check.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use kestrike_tools::fis_controller::{Judged, Judgment};
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{Text, Value};

use super::clock::{Clock, Post};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Asked {
    pub(crate) top: PathBuf,
    pub(crate) hardware_manifest: PathBuf,
    pub(crate) identity: Value,
    pub(crate) receipt: Vec<u8>,
}

pub(crate) struct Answer {
    pub(crate) judged: Judged,
    pub(crate) signal: Option<&'static Delivered>,
    pub(crate) reads: bool,
    pub(crate) rewrite: Option<(PathBuf, Vec<u8>)>,
    /// The link at the first path is made anew to name the second path.
    pub(crate) relink: Option<(PathBuf, PathBuf)>,
    pub(crate) later: Option<(Clock, &'static Delivered)>,
    pub(crate) spoil: Option<(Clock, PathBuf, Option<&'static Delivered>)>,
}

#[derive(Default)]
pub(crate) struct Judges {
    answers: VecDeque<Answer>,
    pub(crate) log: Vec<Asked>,
}

impl Judges {
    pub(crate) fn reasons(&mut self, reasons: &[&str]) {
        let reasons = reasons.iter().map(|reason| Text::from(*reason)).collect();
        self.answer(Judged::Reasons(reasons));
    }

    pub(crate) fn answer(&mut self, judged: Judged) {
        self.answers.push_back(Answer {
            judged,
            signal: None,
            reads: false,
            rewrite: None,
            relink: None,
            later: None,
            spoil: None,
        });
    }

    pub(crate) fn signalled(&mut self, delivered: &'static Delivered, reads: bool) {
        self.answers.push_back(Answer {
            judged: Judged::Reasons(Vec::new()),
            signal: Some(delivered),
            reads,
            rewrite: None,
            relink: None,
            later: None,
            spoil: None,
        });
    }

    pub(crate) fn rewriting(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.answers.push_back(Answer {
            judged: Judged::Reasons(Vec::new()),
            signal: None,
            reads: false,
            rewrite: Some((path, bytes)),
            relink: None,
            later: None,
            spoil: None,
        });
    }

    /// An answer that credits the receipt and, while it judges, makes the link at `link` anew to
    /// name `target`.
    pub(crate) fn relinking(&mut self, link: PathBuf, target: PathBuf) {
        self.answers.push_back(Answer {
            judged: Judged::Reasons(Vec::new()),
            signal: None,
            reads: false,
            rewrite: None,
            relink: Some((link, target)),
            later: None,
            spoil: None,
        });
    }

    pub(crate) fn later(&mut self, clock: Clock, delivered: &'static Delivered) {
        self.answers.push_back(Answer {
            judged: Judged::Reasons(Vec::new()),
            signal: None,
            reads: false,
            rewrite: None,
            relink: None,
            later: Some((clock, delivered)),
            spoil: None,
        });
    }

    pub(crate) fn spoiling(
        &mut self,
        clock: Clock,
        log: PathBuf,
        delivered: Option<&'static Delivered>,
    ) {
        self.answers.push_back(Answer {
            judged: Judged::Reasons(Vec::new()),
            signal: None,
            reads: false,
            rewrite: None,
            relink: None,
            later: None,
            spoil: Some((clock, log, delivered)),
        });
    }

    pub(crate) fn judge(
        &mut self,
        record: &mut Record<'_>,
        judgment: &Judgment<'_>,
    ) -> Result<Judged, Interrupted> {
        record.read()?;
        self.log.push(Asked {
            top: judgment.top.to_path_buf(),
            hardware_manifest: judgment.hardware_manifest.to_path_buf(),
            identity: judgment.identity.clone(),
            receipt: judgment.receipt.to_vec(),
        });
        let answer = self
            .answers
            .pop_front()
            .expect("the case scripted an answer for each judgment");
        if let Some((path, bytes)) = answer.rewrite {
            std::fs::write(path, bytes).expect("the receipt is replaced");
        }
        if let Some((link, target)) = answer.relink {
            std::fs::remove_file(&link).expect("the link is taken away");
            std::os::unix::fs::symlink(target, link).expect("the link is made anew");
        }
        if let Some((clock, delivered)) = answer.later {
            clock.step(Duration::from_millis(1));
            clock.signal_at(
                clock.now() as f64 / 1e9 + 0.0005,
                Signal::Terminate,
                delivered,
            );
        }
        if let Some((clock, log, delivered)) = answer.spoil {
            clock.step(Duration::from_millis(1));
            let at = clock.now() as f64 / 1e9 + 0.0005;
            if let Some(delivered) = delivered {
                clock.signal_at(at, Signal::Terminate, delivered);
            }
            clock.post_at(at, log, Post::Append(b"{no json\n".to_vec()));
        }
        if let Some(delivered) = answer.signal {
            delivered.deliver(Signal::Terminate);
            if answer.reads {
                record.read()?;
            }
        }
        Ok(answer.judged)
    }
}
