use std::io::{self, Write};
use std::time::Duration;

use kestrike_tools::host_stop::{Delivered, Signal};
use kestrike_tools::json::Value;

use crate::fis_support::close_out::{Campaigned, Tap};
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
