//! The forms the lines of both cases share: a command's status and the word it ended under, what a driver
//! recorded, and the register words of a stop.
//!
//! A line is a name and then fields, each a word and its value, in an order the cases beside each run hold. A
//! reader of the pass looks for the word a command ended under, so [`ending`] gives each status exactly one.

use super::super::super::disk::SpdkDisk;
use super::super::super::native::Native;
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT};
use crate::storage::{Classification, ControllerEvent, DeviceStatus};

/// A command's raw status as a line's field: the NVMe status word, or a kernel result.
pub(super) fn status_field(status: DeviceStatus) -> String {
    match status {
        DeviceStatus::Nvme(raw) => format!("{raw:#06x}"),
        DeviceStatus::Kernel(result) => format!("kernel:{result}"),
        DeviceStatus::Unsent => "unsent".to_owned(),
    }
}

/// How a command with `status` ended, as the word a reader of the pass looks for: `success`; `abort` for Command
/// Abort Requested, Command Aborted due to SQ Deletion and a Preempt-and-Abort's abort; `conflict` for a
/// reservation conflict; and `error` for every other status. A kernel result is such another status whatever its
/// value: the driver of these runs ends each command with an NVMe status, and a kernel result's success depends
/// on a transfer length these lines do not hold.
pub(super) fn ending(status: DeviceStatus) -> &'static str {
    if matches!(status, DeviceStatus::Kernel(_)) {
        return "error";
    }
    if status.classify(0) == Classification::Success {
        return "success";
    }
    if ControllerEvent::of_status(status).is_some() {
        return "abort";
    }
    match status.generic_code() {
        Some(RESERVATION_CONFLICT) => "conflict",
        Some(PREEMPT_ABORTED) => "abort",
        _ => "error",
    }
}

/// A controller event as a line's field.
pub(super) fn event_field(event: Option<ControllerEvent>) -> String {
    event.map_or("none".to_owned(), |event| format!("{event:?}"))
}

/// What a driver recorded: its first controller event, its timeout reports with the queue pair and command ID of
/// the last one, and whether it turned gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Recorded {
    pub(super) event: Option<ControllerEvent>,
    pub(super) timeouts: u64,
    pub(super) last: Option<(usize, u16)>,
    pub(super) gone: bool,
}

impl Recorded {
    /// Reads `disk`'s event and timeout reports; `gone` is its caller's reading of the loss.
    pub(super) fn of<N: Native>(disk: &mut SpdkDisk<'_, N>, gone: bool) -> Self {
        let (timeouts, last) = disk.timeouts();
        Self {
            event: disk.controller_event(),
            timeouts,
            last,
            gone,
        }
    }

    /// The fields both cases print for a driver.
    pub(super) fn fields(&self) -> String {
        let last = (self.last).map_or("none".to_owned(), |(qpair, cid)| {
            format!("{qpair:#x}:{cid}")
        });
        format!(
            "event {} timeouts {} last {last} gone {}",
            event_field(self.event),
            self.timeouts,
            u8::from(self.gone)
        )
    }
}

/// The CC and CSTS words a stop read last, as fields.
pub(super) fn register_fields(cc: u32, csts: u32) -> String {
    format!("cc {cc:#010x} csts {csts:#010x}")
}

#[test]
fn each_status_ends_under_the_word_the_pass_reads() {
    let generic = |code: u16| DeviceStatus::Nvme(code << 1);
    for (status, word) in [
        (generic(0), "success"),
        (DeviceStatus::Nvme(1), "success"),
        (generic(0x07), "abort"),
        (generic(0x08), "abort"),
        (generic(0x1b), "abort"),
        (generic(0x83), "conflict"),
        (generic(0x06), "error"),
        (DeviceStatus::Nvme(0x0200 | (0x83 << 1)), "error"),
        (DeviceStatus::Kernel(-5), "error"),
        (DeviceStatus::Kernel(0), "error"),
        (DeviceStatus::Kernel(16384), "error"),
    ] {
        assert_eq!(ending(status), word, "{status:?}");
    }
    assert_eq!(status_field(generic(0x83)), "0x0106");
    assert_eq!(status_field(DeviceStatus::Kernel(-5)), "kernel:-5");
    let recorded = Recorded {
        event: Some(ControllerEvent::Abort),
        timeouts: 2,
        last: Some((0x3000, 7)),
        gone: true,
    };
    assert_eq!(
        recorded.fields(),
        "event Abort timeouts 2 last 0x3000:7 gone 1"
    );
    let quiet = Recorded {
        event: None,
        timeouts: 0,
        last: None,
        gone: false,
    };
    assert_eq!(quiet.fields(), "event none timeouts 0 last none gone 0");
    assert_eq!(
        register_fields(0x0046_0000, 0),
        "cc 0x00460000 csts 0x00000000"
    );
}
