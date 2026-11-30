use std::io::{self, Write};

use kestrike_tools::host_stop::{Delivered, Signal};

use crate::fis_support::close_out::Campaigned;
use crate::fis_support::delivered as store;
use crate::fis_support::episode::Scene;
use crate::fis_support::service::Run;

const LATENCY: &str = "fis-read-latency";

const BOTH: [&str; 3] = ["campaign", "--profiles", "fis-read-latency fis-pause"];

struct Delivering {
    lines: Vec<u8>,
    delivered: Option<(&'static Delivered, &'static str)>,
}

impl Write for Delivering {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.lines.extend_from_slice(bytes);
        if let Some((delivered, line)) = self.delivered
            && String::from_utf8_lossy(&self.lines).contains(line)
        {
            delivered.deliver(Signal::Terminate);
            self.delivered = None;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn campaign(
    label: &str,
    run: Run,
    signal_at: Option<&'static str>,
) -> (Campaigned, String, &'static Delivered) {
    let mut scene = Scene::new(label, LATENCY);
    let delivered = store();
    scene.signals = Some(delivered);
    let mut out = Delivering {
        lines: Vec::new(),
        delivered: signal_at.map(|line| (delivered, line)),
    };
    let ran = scene.campaigned(run, Vec::new(), "e1-fis-read-latency", &BOTH, &mut out);
    let shown = String::from_utf8(out.lines).expect("the lines are UTF-8");
    (ran, shown, delivered)
}

#[test]
fn a_signal_recorded_between_two_episodes_ends_the_campaign_before_the_next_starts() {
    let (ran, out, delivered) = campaign(
        "campaign-signal",
        Run::default(),
        Some("fis-read-latency: HELD\n"),
    );
    assert_eq!(ran.code, 5, "{out}{}", ran.err);
    assert_eq!(
        out,
        "fis-read-latency: HELD\n\
         - fis-write-latency: unrun; this host is not provisioned for it\n\
         - fis-pause: unrun; the campaign was interrupted\n\
         - fis-family-stop: unrun; this host is not provisioned for it\n\
         - fis-read-latency-multi-attach: unrun; this host is not provisioned for it\n\
         - fis-write-latency-multi-attach: unrun; this host is not provisioned for it\n\
         - fis-family-stop-multi-attach: unrun; this host is not provisioned for it\n\
         - the matrix credits only with every profile HELD; 6 unrun\n"
    );
    assert_eq!(
        ran.calls
            .iter()
            .filter(|call| *call == "fis start-experiment")
            .count(),
        1,
        "no later profile was injected: {:?}",
        ran.calls
    );
    assert_eq!(delivered.stored(), Some(Signal::Terminate));
}

#[test]
fn a_signal_recorded_while_an_unrun_line_is_written_ends_the_campaign_before_the_next_starts() {
    let (ran, out, delivered) = campaign(
        "campaign-signal-unrun",
        Run::default(),
        Some("- fis-write-latency: unrun"),
    );
    assert_eq!(ran.code, 5, "{out}{}", ran.err);
    assert!(
        out.contains("\n- fis-pause: unrun; the campaign was interrupted\n"),
        "{out}"
    );
    assert!(out.ends_with("; 6 unrun\n"), "{out}");
    assert_eq!(
        ran.calls
            .iter()
            .filter(|call| *call == "fis start-experiment")
            .count(),
        1,
        "no later profile was injected: {:?}",
        ran.calls
    );
    assert_eq!(delivered.stored(), Some(Signal::Terminate));
}

#[test]
fn a_campaign_with_no_signal_between_its_episodes_runs_the_next_profile() {
    let (ran, out, delivered) = campaign("campaign-quiet", Run::default(), None);
    assert!(
        out.starts_with("fis-read-latency: HELD\n"),
        "{out}{}",
        ran.err
    );
    assert!(
        out.contains("\nfis-pause: INCONCLUSIVE: the controller failed: FileNotFoundError: "),
        "the next profile ran to its case's start, which the one queued case cannot serve: {out}"
    );
    assert!(out.ends_with("; 5 unrun\n"), "{out}");
    assert_eq!(ran.code, 1, "{out}{}", ran.err);
    assert_eq!(
        ran.calls
            .iter()
            .filter(|call| *call == "ec2 describe-volumes")
            .count(),
        4,
        "the next profile described its targets: {:?}",
        ran.calls
    );
    assert!(!out.contains("the campaign was interrupted"), "{out}");
    assert_eq!(delivered.stored(), None);
}

const EPISODE: [&str; 3] = ["episode", "--profile", LATENCY];

#[test]
fn a_signal_recorded_before_the_first_episode_ends_it_with_a_receipt_and_exit_5() {
    let mut scene = Scene::new("campaign-early-signal", LATENCY);
    let delivered = store();
    delivered.deliver(Signal::Terminate);
    scene.signals = Some(delivered);
    let mut out = Vec::new();
    let ran = scene.campaigned(Run::default(), Vec::new(), "e1", &EPISODE, &mut out);
    let out = String::from_utf8(out).expect("UTF-8");
    assert_eq!(ran.code, 5, "{out}{}", ran.err);
    assert!(
        out.starts_with(
            "fis-read-latency: INCONCLUSIVE: the controller was interrupted by signal 15"
        ),
        "{out}"
    );
    assert!(
        ran.receipt.is_some(),
        "the interrupted episode wrote its receipt"
    );
    assert!(
        !ran.calls.iter().any(|call| call == "fis start-experiment"),
        "nothing was started: {:?}",
        ran.calls
    );
}

#[test]
fn a_signal_standing_when_the_one_episode_returns_raises_its_code_to_5() {
    let mut scene = Scene::new("episode-late-signal", LATENCY);
    let delivered = store();
    scene.signals = Some(delivered);
    let mut out = Delivering {
        lines: Vec::new(),
        delivered: Some((delivered, "fis-read-latency: HELD\n")),
    };
    let ran = scene.campaigned(Run::default(), Vec::new(), "e1", &EPISODE, &mut out);
    assert_eq!(
        ran.code,
        5,
        "{}{}",
        String::from_utf8_lossy(&out.lines),
        ran.err
    );
    let mut quiet = Scene::new("episode-quiet", LATENCY);
    quiet.signals = Some(store());
    let mut lines = Vec::new();
    let ran = quiet.campaigned(Run::default(), Vec::new(), "e1", &EPISODE, &mut lines);
    assert_eq!(
        ran.code,
        0,
        "{}{}",
        String::from_utf8_lossy(&lines),
        ran.err
    );
}

#[test]
fn an_entry_reads_kestrike_mappings_from_the_environment_it_is_given() {
    let mut scene = Scene::new("episode-mappings", LATENCY);
    let given = scene.path("mappings");
    assert_ne!(
        std::env::var_os("KESTRIKE_MAPPINGS").as_deref(),
        Some(given.as_os_str()),
        "the test process names another mappings file"
    );
    let mut out = Vec::new();
    let ran = scene.campaigned(Run::default(), Vec::new(), "e1", &EPISODE, &mut out);
    assert_eq!(
        ran.code, 0,
        "the target check read the given mappings: {}",
        ran.err
    );
    let asked = scene.plane.judges.log.first().expect("the judge was asked");
    let path = crate::fis_support::member(&asked.identity, &["mappings", "path"]);
    assert_eq!(
        path,
        &kestrike_tools::json::Value::String(kestrike_tools::json::Text::from_os(
            given.as_os_str()
        )),
        "the launch identity names the given mappings"
    );
    let bases = &scene.plane.starts.bases;
    assert_eq!(bases.len(), 1, "one case started");
    assert!(
        bases[0]
            .iter()
            .any(|(name, value)| name == "KESTRIKE_MAPPINGS" && value == given.as_os_str()),
        "the case starts under the given mappings"
    );
}

#[test]
fn a_later_episode_whose_state_cannot_be_built_drops_the_earlier_codes_and_the_matrix_line() {
    let mut scene = Scene::new("campaign-defect", LATENCY);
    let artifacts = scene.path("artifacts");
    std::fs::create_dir_all(&artifacts).expect("the artifacts directory is made");
    std::os::unix::fs::symlink(
        scene.path("elsewhere"),
        artifacts.join("fis-fis-pause-e1-fis-pause.json"),
    )
    .expect("the link is planted");
    let mut out = Vec::new();
    let ran = scene.campaigned(
        Run::default(),
        Vec::new(),
        "e1-fis-read-latency",
        &BOTH,
        &mut out,
    );
    let out = String::from_utf8(out).expect("UTF-8");
    assert_eq!(ran.code, 2, "{out}{}", ran.err);
    assert!(out.starts_with("fis-read-latency: HELD\n"), "{out}");
    assert!(out.ends_with(" is a symlink\n"), "{out}");
    assert!(
        out.contains("rejected input: Rejected: the receipt path "),
        "{out}"
    );
    assert!(!out.contains("the matrix credits"), "{out}");
    let mut control = Scene::new("campaign-defect-control", LATENCY);
    let mut lines = Vec::new();
    let ran = control.campaigned(
        Run::default(),
        Vec::new(),
        "e1-fis-read-latency",
        &BOTH,
        &mut lines,
    );
    let lines = String::from_utf8(lines).expect("UTF-8");
    assert_ne!(ran.code, 2, "{lines}");
    assert!(lines.contains("the matrix credits"), "{lines}");
}

#[test]
fn a_panic_caught_in_cleanup_stops_the_campaign_behind_an_unconfirmed_end() {
    let mut scene = Scene::new("campaign-panic", LATENCY);
    let taps = vec![crate::fis_support::close_out::Tap::panic(
        "delete-experiment-template",
        1,
    )];
    let mut out = Vec::new();
    let ran = scene.campaigned(Run::default(), taps, "e1-fis-read-latency", &BOTH, &mut out);
    let out = String::from_utf8(out).expect("UTF-8");
    assert!(ran.code >= 1, "{out}{}", ran.err);
    assert!(
        out.contains("- fis-pause: unrun; the previous fault's end is unconfirmed\n"),
        "{out}"
    );
    assert_eq!(
        ran.calls
            .iter()
            .filter(|call| *call == "fis start-experiment")
            .count(),
        1,
        "no later profile was injected"
    );
}

fn long_windows(label: &str, poll: f64) -> (Campaigned, String) {
    use kestrike_tools::json::Value;
    let mut scene = Scene::new(label, LATENCY);
    scene.poll = poll;
    if let Value::Object(contract) = &mut scene.contract {
        contract.insert(
            "effect_timeout_seconds",
            Value::Integer(10_000_000_000u64.into()),
        );
    }
    if let Value::Object(top) = &mut scene.profiles
        && let Some(Value::Object(profiles)) = top.get_mut("profiles")
    {
        for name in [LATENCY, "fis-pause"] {
            if let Some(Value::Object(profile)) = profiles.get_mut(name) {
                profile.insert("case_seconds", Value::Integer(1_000_000_000_000u64.into()));
            }
        }
    }
    let words = [
        BOTH[0],
        BOTH[1],
        BOTH[2],
        "--budget-seconds",
        "100000000000000",
        "--kill-grace-seconds",
        "1e12",
    ];
    let mut out = Vec::new();
    let ran = scene.campaigned(
        Run::default(),
        Vec::new(),
        "e1-fis-read-latency",
        &words,
        &mut out,
    );
    (ran, String::from_utf8(out).expect("UTF-8"))
}

#[test]
fn a_sleep_past_the_clock_s_range_ends_the_campaign_behind_its_cleanup_with_no_receipt() {
    let (ran, out) = long_windows("campaign-overflow", 1e300);
    assert_eq!(ran.code, 1, "{out}{}", ran.err);
    assert_eq!(out, "", "no verdict, unrun or matrix line");
    assert!(
        ran.err
            .starts_with("fis-controller: OverflowError: a sleep of ")
            && ran
                .err
                .ends_with(" s passes the range of the clock's sleep\n")
            && ran.err.lines().count() == 1,
        "{}",
        ran.err
    );
    assert_eq!(ran.receipt, None, "the episode wrote no receipt");
    assert!(
        ran.calls.iter().any(|call| call == "fis stop-experiment"),
        "cleanup ran: {:?}",
        ran.calls
    );
    assert_eq!(
        ran.calls
            .iter()
            .filter(|call| *call == "fis start-experiment")
            .count(),
        1,
        "no later profile was injected: {:?}",
        ran.calls
    );
    let (control, lines) = long_windows("campaign-overflow-control", 0.05);
    assert!(lines.contains("\nfis-pause: "), "{lines}{}", control.err);
    assert!(lines.contains("the matrix credits"), "{lines}");
    assert!(control.receipt.is_some());
}
