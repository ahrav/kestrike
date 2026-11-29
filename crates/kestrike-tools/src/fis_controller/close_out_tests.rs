use std::io;
use std::time::Duration;

use super::{caught, encoded, running, unconfirmed};
use crate::fis_controller::failure::Failure;
use crate::fis_controller::marker::Progress;
use crate::fis_controller::seam::Case;
use crate::fis_controller::section::{Opening, Section};
use crate::host_stop::{Delivered, Interrupted, Record, Signal};
use crate::json::Value;
use crate::text::Text;

fn section() -> Section {
    Section::new(Opening {
        profile: Text::from("fis-read-latency"),
        episode: Text::from("e1"),
        action: Value::Null,
        attachment: Value::Null,
        targets: Value::Array(Vec::new()),
        test_timeout_io_us: Value::Null,
        production_timeout_io_us: Value::Null,
        kernel_nvme_io_timeout: None,
    })
}

fn flagged(progress: &Progress) -> bool {
    let mut section = section();
    unconfirmed(&mut section, progress, Text::from("OSError: gone"));
    assert_eq!(
        section.get("cleanup_failure"),
        Some(&Value::String(Text::from("OSError: gone")))
    );
    assert_eq!(
        section.get("first_failure"),
        Some(&Value::String(Text::from("cleanup failed: OSError: gone")))
    );
    assert_eq!(
        (section.get("verdict"), section.get("status")),
        (
            Some(&Value::String(Text::from("INCONCLUSIVE"))),
            Some(&Value::String(Text::from("CONTROLLER_LOST")))
        )
    );
    section.get("fault_end_unconfirmed") == Some(&Value::Bool(true))
}

#[test]
fn an_escaped_cleanup_failure_leaves_an_experiment_or_a_start_request_without_a_confirmed_restoration_unconfirmed()
 {
    let experiment = |restoration| Progress {
        experiment_id: Some(Text::from("EXP9")),
        restoration,
        ..Progress::default()
    };
    assert!(flagged(&experiment(None)));
    assert!(flagged(&experiment(Some(false))));
    assert!(!flagged(&experiment(Some(true))));
    let requested = |restoration| Progress {
        requested: true,
        restoration,
        ..Progress::default()
    };
    assert!(flagged(&requested(None)));
    assert!(!flagged(&requested(Some(true))));
    assert!(!flagged(&Progress::default()));
}

#[test]
fn an_escaped_cleanup_failure_leaves_a_template_not_confirmed_gone_unconfirmed_under_its_tag() {
    let template = |template_gone| Progress {
        lost_creation: Some(Text::from("template-1")),
        template_gone,
        ..Progress::default()
    };
    assert!(flagged(&template(false)));
    assert!(!flagged(&template(true)));
    let mut section = section();
    unconfirmed(&mut section, &template(false), Text::from("OSError: gone"));
    assert_eq!(
        section.get("template_unconfirmed"),
        Some(&Value::String(Text::from("template-1")))
    );
}

#[test]
fn a_step_that_panics_while_it_holds_the_record_leaves_a_stored_signal_readable() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    record.arm();
    let classed = caught(&mut record, |record| {
        record.hold();
        delivered.deliver(Signal::Terminate);
        panic!("a held step");
    })
    .expect_err("the step panicked");
    assert_eq!(classed, Text::from("panic: a held step"));
    assert_eq!(record.read(), Err(Interrupted(Signal::Terminate)));

    let mut held = Record::new(&delivered);
    held.arm();
    held.hold();
    assert_eq!(
        held.read(),
        Ok(()),
        "a record still held hides the stored signal"
    );
}

#[test]
fn a_panic_s_payload_of_each_kind_is_its_classed_text() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let formatted = caught(&mut record, |_| panic!("a step at {}", 7));
    assert_eq!(formatted, Err::<(), _>(Text::from("panic: a step at 7")));
    let other = caught(&mut record, |_| std::panic::panic_any(7));
    assert_eq!(
        other,
        Err::<(), _>(Text::from("panic: a panic with no message"))
    );
    assert_eq!(caught(&mut record, |_| 3), Ok(3));
}

enum Look {
    Ended,
    Runs,
    Fails,
    Panics,
}

impl Case for Look {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        match self {
            Self::Ended => Ok(Some(0)),
            Self::Runs => Ok(None),
            Self::Fails => Err(io::Error::from_raw_os_error(libc::ECHILD)),
            Self::Panics => panic!("a look that panics"),
        }
    }

    fn wait(&mut self, _: &mut Record<'_>, _: Duration) -> Result<Option<i32>, Failure> {
        unreachable!("the look alone is made")
    }

    fn terminate(&mut self) -> io::Result<()> {
        unreachable!("the look alone is made")
    }

    fn kill(&mut self, _: &mut Record<'_>) -> Result<i32, Failure> {
        unreachable!("the look alone is made")
    }
}

#[test]
fn a_case_whose_look_fails_or_panics_reads_as_one_that_may_still_run() {
    assert!(!running(&mut Look::Ended));
    assert!(running(&mut Look::Runs));
    assert!(running(&mut Look::Fails));
    assert!(running(&mut Look::Panics));
}

#[test]
fn the_verdict_line_carries_a_byte_that_is_no_utf_8_as_that_byte() {
    let line = Text::from_os(std::os::unix::ffi::OsStrExt::from_bytes(
        b"p: INVALID: /d/\xff \xc3\xa9",
    ));
    assert_eq!(encoded(&line), b"p: INVALID: /d/\xff \xc3\xa9\n");
    assert_eq!(line.to_string(), "p: INVALID: /d/\\udcff \u{e9}");
}
