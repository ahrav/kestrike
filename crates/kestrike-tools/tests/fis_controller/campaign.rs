use std::fs;
use std::io::{self, Write};
use std::time::Duration;

use kestrike_tools::host_stop::{Delivered, Signal};
use kestrike_tools::json::{self, Value};

use crate::fis_support::close_out::{Act, Campaigned, Tap, When};
use crate::fis_support::delivered as store;
use crate::fis_support::ending::Closing;
use crate::fis_support::episode::{Scene, volume};
use crate::fis_support::fis::LanePlan;
use crate::fis_support::service::{Aws, Run};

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
    let mut held = Scene::new("episode-held-late-signal", LATENCY);
    let delivered = store();
    held.signals = Some(delivered);
    let mut out = Delivering {
        lines: Vec::new(),
        delivered: Some((delivered, "fis-read-latency: ")),
    };
    let ran = held.campaigned(held_case(), Vec::new(), "e1", &EPISODE, &mut out);
    assert_eq!(
        ran.code,
        4,
        "{}{}",
        String::from_utf8_lossy(&out.lines),
        ran.err
    );
    assert_eq!(delivered.stored(), Some(Signal::Terminate));
}

#[test]
fn an_episode_with_no_name_given_is_named_for_the_process_and_the_wall_clock_s_nanoseconds() {
    let mut scene = Scene::new("episode-default-name", LATENCY);
    scene.unnamed = true;
    let expected = format!("fis-{}-1700000000249999872", std::process::id());
    let mut out = Vec::new();
    let ran = scene.campaigned(Run::default(), Vec::new(), &expected, &EPISODE, &mut out);
    let out = String::from_utf8(out).expect("UTF-8");
    assert_eq!(ran.code, 0, "{out}{}", ran.err);
    let receipt = scene
        .path("artifacts")
        .join(format!("fis-{LATENCY}-{expected}.json"));
    assert!(receipt.is_file(), "{} stands: {out}", receipt.display());
}

#[test]
fn the_receipt_names_the_digest_of_the_profiles_file_s_bytes_as_the_entry_read_them() {
    use kestrike_tools::python::hexdigest;
    let mut scene = Scene::new("episode-profiles-digest", LATENCY);
    let encoded = kestrike_tools::json::line(&scene.profiles);
    let mut bytes = b"\xef\xbb\xbf  ".to_vec();
    bytes.extend_from_slice(encoded.as_bytes());
    bytes.push(b'\n');
    scene.profiles_bytes = Some(bytes.clone());
    let mut out = Vec::new();
    let ran = scene.campaigned(Run::default(), Vec::new(), "e1", &EPISODE, &mut out);
    assert_eq!(ran.code, 0, "{}{}", String::from_utf8_lossy(&out), ran.err);
    let receipt = ran.receipt.expect("the receipt stands");
    let receipt = std::str::from_utf8(&receipt).expect("UTF-8");
    let receipt = kestrike_tools::json::parse(receipt).expect("JSON");
    let digest = crate::fis_support::member(&receipt, &["fis", "fis_profiles_sha256"]);
    assert_eq!(
        digest,
        &Value::String(kestrike_tools::json::Text::from(hexdigest(&bytes)))
    );
    assert_ne!(
        digest,
        &Value::String(kestrike_tools::json::Text::from(hexdigest(
            encoded.as_bytes()
        )))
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
    assert_eq!(ran.code, 1, "{lines}");
    assert!(lines.contains("the matrix credits"), "{lines}");
}

#[test]
fn a_panic_caught_in_cleanup_stops_the_campaign_behind_an_unconfirmed_end() {
    let mut scene = Scene::new("campaign-panic", LATENCY);
    let taps = vec![Tap::panic("delete-experiment-template", 1)];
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

fn at_the_abandon_mark_alone() -> Run {
    let lane = LanePlan::default();
    Run {
        closing: Some(Closing {
            stays: true,
            ..Closing::of(&lane)
        }),
        lane,
        ..Run::default()
    }
}

fn long_windows(label: &str, poll: f64) -> (Campaigned, String) {
    long_run(label, poll, Run::default(), Vec::new())
}

fn long_run(label: &str, poll: f64, run: Run, taps: Vec<Tap>) -> (Campaigned, String) {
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
    let ran = scene.campaigned(run, taps, "e1-fis-read-latency", &words, &mut out);
    (ran, String::from_utf8(out).expect("UTF-8"))
}

#[test]
fn a_sleep_past_the_clock_s_range_ends_the_campaign_behind_its_cleanup_with_no_receipt() {
    let (ran, out) = long_run(
        "campaign-overflow",
        1e300,
        at_the_abandon_mark_alone(),
        Vec::new(),
    );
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
    let behind: Vec<&str> = ran
        .calls
        .iter()
        .skip_while(|call| *call != "fis stop-experiment")
        .map(String::as_str)
        .collect();
    assert_eq!(
        behind,
        [
            "fis stop-experiment",
            "fis get-experiment",
            "ec2 describe-volume-status",
            "fis delete-experiment-template",
            "fis list-experiments"
        ],
        "cleanup went on behind the stop to the template's deletion"
    );
    assert_eq!(
        ran.waits,
        [
            Some(Duration::from_secs(10_000_000_000)),
            Some(Duration::from_secs(100))
        ],
        "cleanup ended the case: one effect timeout behind the abandon mark, then the lane's close"
    );
    assert_eq!(
        ran.signals,
        Vec::<&str>::new(),
        "the case, which ends at the abandon mark alone, ended without a signal"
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

fn starts(ran: &Campaigned) -> usize {
    ran.calls
        .iter()
        .filter(|call| *call == "fis start-experiment")
        .count()
}

fn held_case() -> Run {
    let lane = LanePlan::default();
    Run {
        closing: Some(Closing {
            exit: 4,
            ..Closing::of(&lane)
        }),
        lane,
        ..Run::default()
    }
}

#[test]
fn a_campaign_stops_behind_an_episode_whose_case_left_custody_held_with_or_without_a_signal() {
    for (label, at) in [
        ("campaign-held", None),
        ("campaign-held-signal", Some("fis-read-latency: ")),
    ] {
        let (ran, out, delivered) = campaign(label, held_case(), at);
        assert_eq!(ran.code, 4, "{label}: {out}{}", ran.err);
        assert!(
            out.contains("\n- fis-pause: unrun; custody is held\n"),
            "{label}: {out}"
        );
        assert!(out.ends_with("; 6 unrun\n"), "{label}: {out}");
        assert_eq!(starts(&ran), 1, "{label}: {:?}", ran.calls);
        assert_eq!(
            delivered.stored(),
            at.map(|_| Signal::Terminate),
            "{label}: the signal behind the held episode stays stored"
        );
    }
}

#[test]
fn a_campaign_stops_behind_an_episode_that_took_its_signal_and_returned_5() {
    let mut scene = Scene::new("campaign-interrupted", LATENCY);
    let delivered = store();
    let run = Run {
        signal: Some(("get-experiment", 1, delivered)),
        ..Run::default()
    };
    let mut out = Vec::new();
    let ran = scene.campaigned(run, Vec::new(), "e1-fis-read-latency", &BOTH, &mut out);
    let out = String::from_utf8(out).expect("UTF-8");
    assert_eq!(ran.code, 5, "{out}{}", ran.err);
    assert!(
        out.starts_with(
            "fis-read-latency: INCONCLUSIVE: the controller was interrupted by signal 15"
        ),
        "{out}"
    );
    assert!(
        out.contains("\n- fis-pause: unrun; the campaign was interrupted\n"),
        "{out}"
    );
    assert!(out.ends_with("; 6 unrun\n"), "{out}");
    assert_eq!(delivered.stored(), None, "the episode took its signal");
    assert_eq!(starts(&ran), 1, "{:?}", ran.calls);
    assert!(!out.contains("\nfis-pause: "), "{out}");
}

fn two_codes(label: &str, first: Vec<Value>, later: Vec<Value>) -> (Campaigned, String) {
    let run = Run {
        aws: Aws {
            volumes: first,
            volumes_later: Some((2, later)),
            ..Aws::default()
        },
        ..Run::default()
    };
    let mut scene = Scene::new(label, LATENCY);
    let mut out = Vec::new();
    let ran = scene.campaigned(run, Vec::new(), "e1-fis-read-latency", &BOTH, &mut out);
    (ran, String::from_utf8(out).expect("UTF-8"))
}

#[test]
fn a_campaign_goes_on_past_episodes_that_exit_1_or_2_and_returns_the_most_severe_code() {
    let untagged = || vec![volume(&[("Tags", "[]")])];
    let (ran, out) = two_codes("campaign-2-then-1", untagged(), vec![Value::Null]);
    assert!(out.starts_with("fis-read-latency: INVALID: "), "{out}");
    assert!(
        out.contains("\nfis-pause: INCONCLUSIVE: "),
        "{out}{}",
        ran.err
    );
    assert!(!out.contains("- fis-pause: unrun"), "{out}");
    assert!(out.ends_with("; 5 unrun\n"), "{out}");
    assert_eq!(ran.code, 2, "{out}{}", ran.err);
    assert_eq!(starts(&ran), 0, "{:?}", ran.calls);

    let (ran, out) = two_codes("campaign-1-then-2", vec![Value::Null], untagged());
    assert!(out.starts_with("fis-read-latency: INCONCLUSIVE: "), "{out}");
    assert!(out.contains("\nfis-pause: INVALID: "), "{out}{}", ran.err);
    assert!(!out.contains("- fis-pause: unrun"), "{out}");
    assert!(out.ends_with("; 5 unrun\n"), "{out}");
    assert_eq!(ran.code, 2, "{out}{}", ran.err);
    assert_eq!(starts(&ran), 0, "{:?}", ran.calls);

    let (ran, out) = two_codes("campaign-1-then-1", vec![Value::Null], vec![Value::Null]);
    assert!(out.starts_with("fis-read-latency: INCONCLUSIVE: "), "{out}");
    assert!(
        out.contains("\nfis-pause: INCONCLUSIVE: "),
        "{out}{}",
        ran.err
    );
    assert!(out.ends_with("; 5 unrun\n"), "{out}");
    assert_eq!(ran.code, 1, "two episodes that exit 1: {out}{}", ran.err);
    assert_eq!(starts(&ran), 0, "{:?}", ran.calls);
}

/// The fields of the receipt's `fis` section.
fn section(ran: &Campaigned) -> kestrike_tools::json::Object {
    let receipt = ran.receipt.as_ref().expect("the receipt stands");
    let receipt = std::str::from_utf8(receipt).expect("UTF-8");
    match crate::fis_support::member(&crate::fis_support::value(receipt), &["fis"]) {
        Value::Object(section) => section.clone(),
        other => panic!("the receipt holds its section, not {other:?}"),
    }
}

/// One campaign whose first overflow is a sleep of cleanup's reconciliation, behind a run that
/// `run` and `taps` end with a live experiment: the stop's wait meets a poll and an effect window
/// that both pass the clock's range.
fn reconciled(label: &str, run: Run, taps: Vec<Tap>, code: u8, first: &str, unrun: &str) {
    let string = |text: &str| Value::String(kestrike_tools::json::Text::from(text));
    let (ran, out) = long_run(label, 1e300, run, taps);
    assert_eq!(ran.code, code, "{label}: {out}{}", ran.err);
    assert!(
        out.starts_with(&format!("fis-read-latency: INCONCLUSIVE: {first}\n")),
        "{label}: {out}"
    );
    assert!(out.contains(unrun), "{label}: {out}");
    assert!(out.ends_with("; 6 unrun\n"), "{label}: {out}");
    assert!(
        ran.err.starts_with("receipt: ")
            && ran
                .err
                .ends_with("/artifacts/fis-fis-read-latency-e1-fis-read-latency.json\n")
            && ran.err.lines().count() == 1,
        "{label}: {}",
        ran.err
    );
    let section = section(&ran);
    let Some(Value::String(failure)) = section.get("cleanup_failure") else {
        panic!("{label}: cleanup's failure is recorded: {section:?}");
    };
    let failure = failure.to_string();
    assert!(
        failure.starts_with("OverflowError: a sleep of ")
            && failure.ends_with(" s passes the range of the clock's sleep"),
        "{label}: {failure}"
    );
    assert_eq!(
        section.get("first_failure"),
        Some(&string(first)),
        "{label}"
    );
    assert_eq!(
        section.get("status"),
        Some(&string("CONTROLLER_LOST")),
        "{label}"
    );
    assert_eq!(
        section.get("fault_end_unconfirmed"),
        Some(&Value::Bool(true)),
        "{label}"
    );
    assert_eq!(
        section.get("case_exit"),
        Some(&Value::Integer(1u64.into())),
        "{label}: cleanup ended the case behind the overflow"
    );
    let behind: Vec<&str> = ran
        .calls
        .iter()
        .skip_while(|call| *call != "fis stop-experiment")
        .map(String::as_str)
        .collect();
    assert_eq!(
        behind,
        [
            "fis stop-experiment",
            "fis get-experiment",
            "fis delete-experiment-template",
            "fis list-experiments"
        ],
        "{label}: the stop's one reading, then the template's deletion"
    );
    let marker = ran.marker.as_ref().expect("the final marker stands");
    let marker = crate::fis_support::value(std::str::from_utf8(marker).expect("UTF-8"));
    let Value::String(custody) = crate::fis_support::member(&marker, &["custody"]) else {
        panic!("{label}: the marker names its custody: {marker:?}");
    };
    assert!(
        custody.to_string().starts_with(
            "the FIS fault's end is unconfirmed (after the episode): experiment EXP1, "
        ),
        "{label}: {custody}"
    );
    assert_eq!(
        crate::fis_support::member(&marker, &["durable"]),
        &Value::Bool(true),
        "{label}"
    );
    assert_eq!(starts(&ran), 1, "{label}: {:?}", ran.calls);
}

#[test]
fn an_overflow_first_met_in_cleanup_s_reconciliation_is_recorded_and_the_close_out_follows() {
    let plan = || crate::fis_support::fis::Plan {
        unended_behind_stop: 1,
        ..Default::default()
    };
    reconciled(
        "campaign-reconcile-signal",
        Run {
            signal: Some(("get-experiment", 1, store())),
            plan: plan(),
            ..Run::default()
        },
        Vec::new(),
        5,
        "the controller was interrupted by signal 15",
        "- fis-pause: unrun; the campaign was interrupted\n",
    );
    reconciled(
        "campaign-reconcile-fault",
        Run {
            plan: plan(),
            ..Run::default()
        },
        vec![Tap::panic("get-experiment", 1)],
        1,
        "the controller failed: panic: a planted panic at get-experiment 1",
        "- fis-pause: unrun; the previous fault's end is unconfirmed\n",
    );
}

#[test]
fn a_case_wait_past_the_largest_float_ends_the_entry_with_the_overflow_s_line_and_exit_1() {
    let mut scene = Scene::new("episode-wait-overflow", LATENCY);
    scene.profile_set("case_seconds", &format!("1{}", "0".repeat(309)));
    let mut out = Vec::new();
    let run = at_the_abandon_mark_alone();
    let ran = scene.campaigned(run, Vec::new(), "e1", &EPISODE, &mut out);
    assert_eq!(
        (ran.code, String::from_utf8(out).expect("UTF-8"), ran.err),
        (
            1,
            String::new(),
            "fis-controller: OverflowError: a wait's seconds pass the largest float\n".to_owned()
        )
    );
    assert_eq!(ran.receipt, None, "the episode wrote no receipt");
    assert_eq!(
        ran.waits,
        [Some(Duration::from_secs(2)), Some(Duration::from_secs(100))],
        "cleanup ended the case"
    );
    assert_eq!(
        ran.signals,
        Vec::<&str>::new(),
        "the case, which ends at the abandon mark alone, ended without a signal"
    );
    assert_eq!(
        ran.calls.last().map(String::as_str),
        Some("fis list-experiments"),
        "cleanup deleted the template: {:?}",
        ran.calls
    );
    assert!(ran.marker.is_some(), "the arming marker stands");

    let mut control = Scene::new("episode-wait-largest", LATENCY);
    control.profile_set("case_seconds", &format!("1{}", "0".repeat(308)));
    let mut out = Vec::new();
    let ran = control.campaigned(Run::default(), Vec::new(), "e1", &EPISODE, &mut out);
    assert_eq!(
        (ran.code, String::from_utf8(out).expect("UTF-8")),
        (0, "fis-read-latency: HELD\n".to_owned()),
        "{}",
        ran.err
    );
    assert!(ran.receipt.is_some() && ran.marker.is_none());
}

#[test]
fn a_campaign_whose_first_receipt_stands_at_the_next_episode_s_marker_name_runs_both_episodes() {
    let mut scene = Scene::new("campaign-shared-name", "a");
    let Value::Object(file) = &mut scene.profiles else {
        panic!("the profiles file is an object");
    };
    let Some(Value::Object(declared)) = file.get_mut("profiles") else {
        panic!("the profiles file declares its profiles");
    };
    let mut renamed = kestrike_tools::json::Object::new();
    for (name, profile) in declared.iter() {
        let name = match name.to_str().expect("UTF-8") {
            LATENCY => "a",
            "fis-pause" => "a-a",
            other => other,
        };
        renamed.insert(name, profile.clone());
    }
    *declared = renamed;
    scene.custody_name = "artifacts";
    let words = ["campaign", "--profiles", "a a-a", "--episode", "a"];
    let mut out = Vec::new();
    let ran = scene.campaigned(Run::default(), Vec::new(), "a-a", &words, &mut out);
    let out = String::from_utf8(out).expect("UTF-8");
    assert!(out.starts_with("a: HELD\n"), "{out}{}", ran.err);
    assert!(
        out.contains("\na-a: INCONCLUSIVE: the controller failed: FileNotFoundError: "),
        "the next profile ran to its case's start, which the one queued case cannot serve: {out}{}",
        ran.err
    );
    assert!(out.ends_with("; 5 unrun\n"), "{out}");
    assert_eq!(ran.code, 1, "{out}{}", ran.err);
}

const UNTAKEN: &str = "rejected input: BrokenPipeError: [Errno 32] Broken pipe\n";

/// One run with the scene it ran over.
struct Left {
    scene: Scene,
    ran: Campaigned,
    out: String,
}

impl Left {
    /// The lines of the entry at `path` as the support's snapshot reads it, with the scratch
    /// directory's path written as `<d>`, in the spelling of a JSON string and in its own, and
    /// without the two client tokens, which each run draws anew.
    fn shown(&self, bytes: Option<&Vec<u8>>) -> Option<String> {
        let scratch = self.scene.scratch.path().as_os_str();
        let quoted = json::text(&Value::String(json::Text::from_os(scratch)));
        let escaped = &quoted[1..quoted.len() - 1];
        let text = String::from_utf8_lossy(bytes?).replace(escaped, "<d>");
        let text = self.scene.scratch.norm(&text);
        let kept: Vec<&str> = text
            .lines()
            .filter(|line| !line.contains("_token\": "))
            .collect();
        Some(kept.join("\n"))
    }

    fn receipt(&self) -> Option<String> {
        self.shown(self.ran.receipt.as_ref())
    }

    fn marker(&self) -> Option<String> {
        self.shown(self.ran.marker.as_ref())
    }

    /// The file `name` of the scratch directory, read as [`Left::shown`] reads.
    fn file(&self, name: &str) -> Option<String> {
        self.shown(fs::read(self.scene.path(name)).ok().as_ref())
    }
}

/// Runs `words` over a fresh scene that `arrange` prepares. Standard error refuses each write
/// whose bytes start with the text of `refused`, once it has taken as many such writes as the
/// number beside the text.
fn left(
    label: &str,
    refused: Option<(&'static str, usize)>,
    words: &[&str],
    episode: &str,
    arrange: impl Fn(&mut Scene) -> (Run, Vec<Tap>),
) -> Left {
    let mut scene = Scene::new(label, LATENCY);
    scene.err_refused = refused.map(|(text, _)| text);
    scene.err_passes = refused.map_or(0, |(_, passes)| passes);
    let (run, taps) = arrange(&mut scene);
    let mut out = Vec::new();
    let ran = scene.campaigned(run, taps, episode, words, &mut out);
    Left {
        scene,
        ran,
        out: String::from_utf8(out).expect("UTF-8"),
    }
}

fn quiet(_: &mut Scene) -> (Run, Vec<Tap>) {
    (Run::default(), Vec::new())
}

#[test]
fn a_receipt_line_standard_error_refuses_exits_120_as_rejected_input_with_the_control_s_files_and_calls()
 {
    type Arrange = fn(&mut Scene) -> (Run, Vec<Tap>);
    let held = "fis-read-latency: HELD\n";
    let rows: [(&str, u8, &str, Arrange); 4] = [
        ("held-verdict", 0, held, quiet),
        ("quoted \"\u{e9}\\", 0, held, quiet),
        (
            "signal",
            5,
            "fis-read-latency: INCONCLUSIVE: the controller was interrupted by signal 15\n",
            |scene| {
                let delivered = store();
                delivered.deliver(Signal::Terminate);
                scene.signals = Some(delivered);
                quiet(scene)
            },
        ),
        (
            "custody-unknown",
            4,
            "fis-read-latency: INCONCLUSIVE: the case left custody held\n",
            |_| {
                let lane = LanePlan::default();
                let closing = Closing {
                    exit: -9,
                    ..Closing::of(&lane)
                };
                let run = Run {
                    closing: Some(closing),
                    lane,
                    ..Run::default()
                };
                (run, Vec::new())
            },
        ),
    ];
    for (name, code, verdict, arrange) in rows {
        let control = left(&format!("err-{name}"), None, &EPISODE, "e1", arrange);
        assert_eq!((control.ran.code, control.out.as_str()), (code, verdict));
        let line = format!("receipt: {}\n", control.scene.receipt_path().display());
        assert_eq!(control.ran.err, line, "{name}: one receipt line");
        assert!(control.receipt().is_some(), "{name}: the control's receipt");
        assert_eq!(control.marker().is_some(), code == 4, "{name}: the marker");
        let label = format!("err-{name}-refused");
        let refused = left(&label, Some(("receipt: ", 0)), &EPISODE, "e1", arrange);
        assert_eq!(
            (
                refused.ran.code,
                refused.out.as_str(),
                refused.ran.err.as_str()
            ),
            (120, format!("{verdict}{UNTAKEN}").as_str(), ""),
            "{name}"
        );
        assert_eq!(refused.ran.refusals, 1, "{name}: the line is written once");
        assert_eq!(refused.receipt(), control.receipt(), "{name}: the receipt");
        assert_eq!(refused.marker(), control.marker(), "{name}: the marker");
        assert_eq!(refused.ran.calls, control.ran.calls, "{name}: the calls");
    }
}

/// The control runs both profiles: the second one's case cannot start, and its episode ends
/// `INCONCLUSIVE` with a receipt and a fourth `ec2 describe-volumes`.
#[test]
fn a_campaign_stops_as_rejected_input_at_the_receipt_line_standard_error_refuses() {
    let both = |label: &str, refused| left(label, refused, &BOTH, "e1-fis-read-latency", quiet);
    let second = "artifacts/fis-fis-pause-e1-fis-pause.json";
    let control = both("err-campaign", None);
    assert_eq!(control.ran.code, 1, "{}{}", control.out, control.ran.err);
    let ran = "fis-read-latency: HELD\n\
               - fis-write-latency: unrun; this host is not provisioned for it\n\
               fis-pause: INCONCLUSIVE: ";
    assert!(control.out.starts_with(ran), "{}", control.out);
    assert!(control.out.ends_with("; 5 unrun\n"), "{}", control.out);
    assert!(control.file(second).is_some(), "the second receipt");
    let lines: Vec<&str> = control.ran.err.lines().collect();
    assert_eq!(lines.len(), 2, "one receipt line an episode: {lines:?}");

    let first = both("err-campaign-first", Some(("receipt: ", 0)));
    assert_eq!(
        (first.ran.code, first.out.as_str(), first.ran.err.as_str()),
        (
            120,
            format!("fis-read-latency: HELD\n{UNTAKEN}").as_str(),
            ""
        ),
        "the first episode's refused line ends the campaign as rejected input"
    );
    assert_eq!(first.ran.refusals, 1);
    let made = first.ran.calls.len();
    assert!(
        made < control.ran.calls.len() && first.ran.calls[..] == control.ran.calls[..made],
        "the second profile made no call: {:?}",
        first.ran.calls
    );
    assert_eq!(first.receipt(), control.receipt(), "the first receipt");
    assert_eq!(first.file(second), None, "no second receipt");

    let later = both("err-campaign-second", Some(("receipt: ", 1)));
    assert_eq!(later.ran.code, 120, "{}{}", later.out, later.ran.err);
    let verdicts = control
        .out
        .lines()
        .take(3)
        .map(|line| later.scene.scratch.norm(&control.scene.scratch.norm(line)))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        later.scene.scratch.norm(&later.out),
        format!("{verdicts}\n{UNTAKEN}"),
        "both verdicts, then the rejection, and no later line"
    );
    assert_eq!(
        (later.ran.refusals, later.ran.err.lines().count()),
        (1, 1),
        "the first receipt line is taken once and the second refused once: {}",
        later.ran.err
    );
    assert_eq!(later.ran.calls, control.ran.calls, "the calls");
    assert_eq!(later.receipt(), control.receipt(), "the first receipt");
    assert_eq!(
        later.file(second),
        control.file(second),
        "the second receipt"
    );
}

#[test]
fn a_marker_s_line_standard_error_refuses_exits_120_behind_the_overflow_s_line_it_takes() {
    let entry_planted = |scene: &mut Scene| {
        scene.poll = 1e300;
        scene.profile_set("ready_seconds", "10000000000");
        scene.profile_set("case_seconds", "1000000000000");
        let elsewhere = scene.path("elsewhere-marker");
        fs::write(&elsewhere, "kept").expect("the link's target is written");
        let plant = Act::Plant(scene.marker(), elsewhere);
        let lane = LanePlan::default();
        let run = Run {
            closing: Some(Closing {
                exit: -9,
                ignore_abandon: true,
                stays: true,
                ..Closing::of(&lane)
            }),
            lane,
            ..Run::default()
        };
        let taps = vec![Tap::on("describe-volumes", 1, When::Before, plant)];
        (run, taps)
    };
    let words = [
        EPISODE[0],
        EPISODE[1],
        EPISODE[2],
        "--kill-grace-seconds",
        "1e12",
    ];
    let overflow = |err: &str| {
        err.starts_with("fis-controller: OverflowError: a sleep of ")
            && err.ends_with(" s passes the range of the clock's sleep\n")
    };
    let link = Some("<a link to <d>/elsewhere-marker>".to_owned());
    let control = left("err-marker-line", None, &words, "e1", entry_planted);
    assert_eq!((control.ran.code, control.out.as_str()), (1, ""));
    let named = control
        .ran
        .err
        .find("fis-controller: ")
        .expect("the control wrote the overflow's line");
    let (named, uncaught) = control.ran.err.split_at(named);
    assert!(
        named.starts_with("quarantine marker unwritten: ")
            && named.ends_with(": an entry stands at the marker's name\n"),
        "{named}"
    );
    assert!(overflow(uncaught), "{uncaught}");
    assert_eq!(control.marker(), link, "the control's planted link");
    assert_eq!(control.receipt(), None, "the control wrote no receipt");

    let marker = Some(("quarantine marker unwritten: ", 0));
    let refused = left(
        "err-marker-line-refused",
        marker,
        &words,
        "e1",
        entry_planted,
    );
    assert_eq!((refused.ran.code, refused.out.as_str()), (120, ""));
    assert!(
        overflow(&refused.ran.err),
        "the line behind the refused one is written: {}",
        refused.ran.err
    );
    assert_eq!(refused.ran.refusals, 1, "the marker's line is written once");
    assert_eq!(refused.marker(), link, "the planted link stands");
    assert_eq!(refused.file("elsewhere-marker").as_deref(), Some("kept"));
    assert_eq!(refused.receipt(), None, "no receipt, as in the control");
    assert_eq!(refused.ran.calls, control.ran.calls, "the calls");
}

/// The case's start panics ahead of the arming, so custody is unknown and the close-out writes
/// the final marker. A directory at the marker's partial name fails that write, so no marker
/// stands and the receipt's `quarantine` member is the one record of the held host.
#[test]
fn an_exit_4_with_no_marker_becomes_120_where_standard_error_refuses_the_receipt_line() {
    let unmarked = |scene: &mut Scene| {
        let partial = scene.custody().join("fis-e1.json.partial");
        fs::create_dir_all(partial.join("kept")).expect("a directory stands at the partial name");
        (Run::default(), vec![Tap::panic("lane-start", 1)])
    };
    for (label, refused, code) in [
        ("err-unmarked", None, 4),
        ("err-unmarked-refused", Some(("receipt: ", 0)), 120),
    ] {
        let run = left(label, refused, &EPISODE, "e1", unmarked);
        assert_eq!(run.ran.code, code, "{label}: {}{}", run.out, run.ran.err);
        assert!(
            run.out.starts_with("fis-read-latency: INCONCLUSIVE: "),
            "{label}: {}",
            run.out
        );
        assert_eq!(run.out.ends_with(UNTAKEN), refused.is_some(), "{label}");
        let quarantine = match section(&run.ran).get("quarantine") {
            Some(Value::String(text)) => text.to_string(),
            other => panic!("{label}: the receipt names the unwritten marker, not {other:?}"),
        };
        assert!(
            quarantine.starts_with("unwritten: "),
            "{label}: {quarantine}"
        );
        let listed = crate::fis_support::listing(&run.scene.custody());
        assert!(
            !listed.iter().any(|name| name.ends_with(".json")),
            "{label}: no marker holds the host: {listed:?}"
        );
    }
}

/// The three marks stand with bytes of their own before the episode. The bound's failure comes
/// ahead of the step that removes them.
#[test]
fn a_phase_bound_that_is_no_number_exits_1_through_the_entry_and_leaves_the_marks_that_stand() {
    let marks = ["started", "ended", "abandoned"];
    let seeded = |scene: &mut Scene| {
        scene.profile_set("ready_seconds", "NaN");
        fs::create_dir_all(scene.path("artifacts")).expect("the artifacts directory is made");
        for suffix in marks {
            fs::write(scene.mark(suffix), suffix).expect("the mark is seeded");
        }
        quiet(scene)
    };
    let run = left("nan-marks", None, &EPISODE, "e1", seeded);
    let line = "the controller failed: ValueError: cannot convert float NaN to integer";
    assert_eq!(
        (run.ran.code, run.out.as_str()),
        (
            1,
            format!("fis-read-latency: INCONCLUSIVE: {line}\n").as_str()
        ),
        "{}",
        run.ran.err
    );
    assert_eq!(
        section(&run.ran).get("first_failure"),
        Some(&Value::String(line.into()))
    );
    for suffix in marks {
        assert_eq!(
            fs::read(run.scene.mark(suffix)).ok().as_deref(),
            Some(suffix.as_bytes()),
            "the mark {suffix} stands with its bytes"
        );
    }
    assert!(
        !run.ran.calls.iter().any(|call| call.starts_with("fis ")),
        "no call of the fault service: {:?}",
        run.ran.calls
    );
}

/// A writer that lays the fence of a lane's start into a custody directory once the line
/// `at` stands among its lines: a record of the running boot with no process group, under
/// the name `starting-1.json` and for the supervisor 1, as a role leaves it whose ending
/// step unwound.
struct Laying {
    lines: Vec<u8>,
    at: Option<&'static str>,
    custody: std::path::PathBuf,
}

impl Write for Laying {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.lines.extend_from_slice(bytes);
        if let Some(line) = self.at
            && String::from_utf8_lossy(&self.lines).contains(line)
        {
            let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")
                .expect("the boot identity reads");
            let fence = format!(
                "{{\"boot\": \"{}\", \"case\": \"the::case\", \"custody\": \"unknown: the::case \
                 was starting when its supervisor ended\", \"episode\": \"e0\", \"pgid\": null, \
                 \"profile\": \"fis-read-latency\", \"role\": \"owner\", \"supervisor\": 1}}\n",
                boot.trim()
            );
            fs::write(self.custody.join("starting-1.json"), fence).expect("the fence is laid");
            self.at = None;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A file of the hardware lane that holds the host behind an episode keeps the next episode
/// of the campaign unrun. The first episode ends with no hold of its own, and the fence of
/// a lane's start stands in the custody directory behind it, as a role leaves it whose
/// ending step unwound: the role ends with another code than 4, and its file holds the host
/// for this boot. The campaign reads the custody directory behind the episode, names the
/// file, leaves the next profile unrun for a held host and ends with 4. The control is
/// `a_campaign_with_no_signal_between_its_episodes_runs_the_next_profile`, whose second
/// profile runs behind the same first episode with no such file.
///
/// The case rejects a campaign that judges an episode by its code and its own marker
/// alone: it starts the next episode on a host that its next admission would refuse.
#[test]
fn a_lane_s_file_that_holds_the_host_behind_an_episode_keeps_the_next_episode_unrun() {
    let mut scene = Scene::new("campaign-lane-file", LATENCY);
    let mut out = Laying {
        lines: Vec::new(),
        at: Some("fis-read-latency: "),
        custody: scene.custody(),
    };
    let ran = scene.campaigned(
        Run::default(),
        Vec::new(),
        "e1-fis-read-latency",
        &BOTH,
        &mut out,
    );
    let shown = String::from_utf8(out.lines).expect("the lines are UTF-8");
    assert!(
        shown.starts_with("fis-read-latency: HELD\n"),
        "{shown}{}",
        ran.err
    );
    assert_eq!(ran.code, 4, "{shown}{}", ran.err);
    assert!(shown.contains("starting-1.json"), "{shown}");
    assert!(
        shown.contains("\n- fis-pause: unrun; custody is held\n"),
        "{shown}"
    );
    assert_eq!(starts(&ran), 1, "{:?}", ran.calls);
}
