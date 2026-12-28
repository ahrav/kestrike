use std::io;
use std::time::Duration;

use super::{caught, look, unconfirmed};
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
    assert_eq!(classed.classed(), Text::from("panic: a held step"));
    assert_eq!(record.read(), Err(Interrupted(Signal::Terminate)));

    let mut held = Record::new(&delivered);
    held.arm();
    held.hold();
    delivered.deliver(Signal::Interrupt);
    assert_eq!(
        held.read(),
        Ok(()),
        "a record still held hides the stored signal"
    );
    assert_eq!(delivered.stored(), Some(Signal::Interrupt));
}

#[test]
fn a_panic_s_payload_of_each_kind_is_its_classed_text() {
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let classed = |caught: Result<(), super::Fault>| caught.map_err(|fault| fault.classed());
    let formatted = caught(&mut record, |_| panic!("a step at {}", 7));
    assert_eq!(classed(formatted), Err(Text::from("panic: a step at 7")));
    let other = caught(&mut record, |_| std::panic::panic_any(7));
    assert_eq!(
        classed(other),
        Err(Text::from("panic: a panic with no message"))
    );
    let bomb = caught(&mut record, |_| std::panic::panic_any(Bomb));
    assert_eq!(
        classed(bomb),
        Err(Text::from("panic: a panic with no message"))
    );
    assert_eq!(
        caught(&mut record, |_| 3).map_err(|fault| fault.classed()),
        Ok(3)
    );
}

struct Bomb;

impl Drop for Bomb {
    fn drop(&mut self) {
        panic!("a payload whose drop panics");
    }
}

#[derive(Debug)]
struct Loud;

impl std::fmt::Display for Loud {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("an error whose drop panics")
    }
}

impl std::error::Error for Loud {}

impl Drop for Loud {
    fn drop(&mut self) {
        panic!("an error whose drop panics");
    }
}

enum Look {
    Ended,
    Died,
    Runs,
    Fails,
    Panics,
    Bombs,
    Loud,
}

impl Case for Look {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        match self {
            Self::Ended => Ok(Some(0)),
            Self::Died => Ok(Some(-9)),
            Self::Runs => Ok(None),
            Self::Fails => Err(io::Error::from_raw_os_error(libc::ECHILD)),
            Self::Panics => panic!("a look that panics"),
            Self::Bombs => std::panic::panic_any(Bomb),
            Self::Loud => Err(io::Error::other(Loud)),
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
    assert_eq!(look(&mut Look::Ended), Some(0));
    assert_eq!(look(&mut Look::Died), Some(-9));
    assert_eq!(look(&mut Look::Runs), None);
    assert_eq!(look(&mut Look::Fails), None);
    assert_eq!(look(&mut Look::Panics), None);
    assert_eq!(look(&mut Look::Bombs), None);
    assert_eq!(look(&mut Look::Loud), None);
}

/// Builds an episode over the checked-in profiles in a scratch directory and hands it to `body` with
/// that directory.
fn with_episode<T>(
    body: impl FnOnce(&mut crate::fis_controller::Episode<'_, Look>, &std::path::Path) -> T,
) -> T {
    use crate::fis_controller::{Episode, Invocation, check_manifest, check_operator};
    use crate::host_stop::Disk;
    use std::path::Path;

    let scratch = crate::paths::tests::Scratch::new("fis-close-out-unit");
    let top = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves");
    let parsed = |text: &str| crate::json::parse(text).expect("the fixture parses");
    let profiles = parsed(
        &std::fs::read_to_string(top.join("scripts/fis-profiles.json")).expect("the profiles read"),
    );
    let manifest = check_manifest(&profiles).expect("the checked-in profiles are admitted");
    let contract = parsed(
        r#"{"account": "111122223333", "region": "us-east-1", "role_arn": "arn:aws:iam::1:role/fis",
            "volumes": ["vol-0123456789abcdef0"], "attachments": {"vol-0123456789abcdef0": ["i-1"]},
            "effect_timeout_seconds": 2, "stop_alarms": []}"#,
    );
    let operator = check_operator(&contract).expect("the contract is admitted");
    let (observer, artifacts, custody) = (
        scratch.0.join("observer").into_os_string(),
        scratch.0.join("artifacts").into_os_string(),
        scratch.0.join("custody").into_os_string(),
    );
    let hardware = crate::hardware_lane::manifest_path(&top);
    let lane = Text::from("true");
    let environ = Vec::new();
    let invocation = Invocation {
        episode: "unit".as_ref(),
        observer: &observer,
        artifacts: &artifacts,
        custody: &custody,
        hardware_manifest: &hardware,
        lane: &lane,
        aws_seconds: 10.0,
        poll: 0.02,
        top: &top,
        environ: &environ,
        reservation: None,
        profiles_sha256: None,
    };
    let name = Text::from("fis-read-latency");
    let mut episode: Episode<'_, Look> =
        Episode::new(&Disk, invocation, manifest, &name, &operator).expect("the episode is built");
    body(&mut episode, &scratch.0)
}

#[test]
fn a_final_marker_that_cannot_be_composed_passes_out_with_no_marker_and_no_quarantine() {
    use crate::fis_controller::Stopped;
    use crate::host_stop::Disk;

    with_episode(|episode, scratch| {
        episode.insert("fault_end_unconfirmed", Value::Bool(true));
        episode.insert(
            "unconfirmed_experiments",
            Value::Integer(crate::json::Integer::from(3_u64)),
        );
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut closing = super::Closing {
            episode: &mut *episode,
            interrupted: false,
        };
        let settled = closing.settle(&Disk, &mut record);
        assert!(
            matches!(settled, Err(Stopped::Failed(Failure::Unreadable(_)))),
            "{settled:?}"
        );
        assert!(!episode.section.contains("quarantine"));
        let marker = scratch.join("custody").join("fis-unit.json");
        assert!(!marker.exists(), "no marker is written");

        episode
            .section
            .remove("unconfirmed_experiments")
            .expect("the member is the close-out's to remove");
        let mut closing = super::Closing {
            episode: &mut *episode,
            interrupted: false,
        };
        assert!(matches!(closing.settle(&Disk, &mut record), Ok(true)));
        assert!(episode.section.contains("quarantine"));
        assert!(marker.exists());
    });
}

/// The bytes an episode of the profile `p` writes to standard output for the verdict `INVALID`
/// with `reason` as its first failure. The episode writes no line to standard error.
fn verdict_line(reason: Text) -> Vec<u8> {
    with_episode(|episode, _| {
        episode.section.fail(
            crate::fis_controller::section::Verdict::Invalid,
            reason,
            None,
        );
        let closing = super::Closing {
            episode: &mut *episode,
            interrupted: false,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        closing
            .lines(&Text::from("p"), false, &mut out, &mut err)
            .expect("the lines are written");
        assert!(err.is_empty());
        out
    })
}

#[test]
fn the_verdict_line_of_an_episode_writes_a_path_s_byte_that_is_no_utf_8_as_its_escape() {
    let reason = Text::from_os(std::os::unix::ffi::OsStrExt::from_bytes(
        b"/d/\xff \xc3\xa9",
    ));
    assert_eq!(
        verdict_line(reason),
        "p: INVALID: /d/\\udcff \u{e9}\n".as_bytes()
    );
}

#[test]
fn a_verdict_line_with_a_surrogate_that_stands_for_no_byte_is_written_escaped() {
    let Ok(Value::String(reason)) = crate::json::parse(r#""\ud800 \udcff""#) else {
        panic!("the reason is a string");
    };
    assert_eq!(verdict_line(reason), b"p: INVALID: \\ud800 \\udcff\n");
}

/// The verdict's line is one line whatever its first failure holds. The failure holds a carriage
/// return and a line feed, U+2028 and the no-break space U+00A0. An episode that writes the line
/// as it stands writes more than one line here. One that replaces a line feed alone leaves the
/// carriage return and U+2028, at each of which a reader of lines ends a line, and one that writes
/// the line through `Text::repr` writes U+00A0 as `\xa0`.
#[test]
fn a_first_failure_that_holds_a_line_feed_leaves_the_verdict_line_whole() {
    assert_eq!(
        verdict_line(Text::from("a\r\nb\u{2028}c\u{a0}d")),
        "p: INVALID: a\\r\\nb\\u2028c\u{a0}d\n".as_bytes()
    );
}

#[test]
fn an_escaped_cleanup_failure_keeps_a_recorded_exit_and_a_recorded_custody_reason() {
    use crate::fis_controller::failure::SystemError;

    let escaped = |recorded: Option<&str>| {
        with_episode(|episode, _| {
            episode.case = Some(Look::Died);
            if let Some(key) = recorded {
                episode.insert(key, Value::String(Text::from("recorded")));
            }
            let mut closing = super::Closing {
                episode: &mut *episode,
                interrupted: false,
            };
            let refused = io::Error::from_raw_os_error(libc::ENOSPC);
            closing.escaped(&super::Fault::Failed(Failure::System(SystemError::of(
                &refused,
                &[],
            ))));
            episode.section.get("custody_unknown").cloned()
        })
    };
    assert_eq!(escaped(Some("case_exit")), None);
    assert_eq!(
        escaped(Some("custody_unknown")),
        Some(Value::String(Text::from("recorded")))
    );
    assert_eq!(
        escaped(None),
        Some(Value::String(Text::from(
            "cleanup failed and the lane's supervisor died by signal 9; its case group may still \
             hold the devices"
        )))
    );
}
