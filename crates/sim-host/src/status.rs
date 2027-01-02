//! `sim-host status`: the local health record with its shares, its age and
//! a verdict. Exit 2 is critical, 1 a warning and 0 healthy.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::health::{Health, Phase};

/// The reason of a record whose current root has an alarm. The watch opens an alert for it.
pub const ALARM: &str = "alarm";
/// The most bytes of a record's text one reason quotes.
pub const CAUSE_MAX: usize = 256;

/// `caused` appends the record's `text` to `reason`, so a reader that copies
/// the reason keeps its cause. A text longer than [`CAUSE_MAX`] bytes is
/// quoted up to that bound, followed by its whole length. An absent or
/// empty text returns `reason` unchanged.
fn caused(reason: String, text: Option<&str>) -> String {
    match text.filter(|text| !text.is_empty()) {
        None => reason,
        Some(text) if text.len() <= CAUSE_MAX => format!("{reason}: {text}"),
        Some(text) => format!(
            "{reason}: {} (cut from {} bytes)",
            crate::file::cut(text, CAUSE_MAX),
            text.len()
        ),
    }
}

#[derive(Debug, PartialEq)]
pub struct Verdict {
    pub code: u8,
    pub report: Value,
}

/// What `status` says where the open of `record` finds no entry: a
/// `--state` at which nothing stands, as at a mistyped path, is told from
/// the state directory of a runner that has written no record. The
/// command line refuses an empty `--state`, which would name the current
/// directory and read here as one that does not exist.
fn absent(state: &Path, record: &Path) -> String {
    match state.is_dir() {
        true => format!("no health record: {} does not exist", record.display()),
        false => format!(
            "no health record: the state directory {} does not exist",
            state.display()
        ),
    }
}

/// The verdict of the health record in `state` at the second that `clock`
/// gives, which is read behind the record: the runner can replace the
/// record between the two reads, and a clock read first would rate that
/// one as written in the future. Where the record
/// does not read, the report's `error` names its path: the path stands
/// ahead of an error of the operating system, which carries none, and
/// ahead of the record reader's refusal, which states what the record is
/// not; an error that `file::read` makes itself names the path it read.
pub fn status(state: &Path, clock: impl FnOnce() -> u64) -> Verdict {
    let record = crate::health::path(state);
    let health = match crate::file::read(&record, crate::health::BOUND) {
        Ok(Some(bytes)) => {
            crate::health::parse(&bytes).map_err(|error| format!("{} {error}", record.display()))
        }
        Ok(None) => Err(absent(state, &record)),
        Err(error) if error.raw_os_error().is_some() => {
            Err(format!("{}: {error}", record.display()))
        }
        Err(error) => Err(error.to_string()),
    };
    match health {
        Ok(health) => judge(&health, clock()),
        Err(error) => Verdict {
            code: 2,
            report: json!({"error": error, "verdict": "unknown"}),
        },
    }
}

pub fn share(cpu: Option<u64>, capacity: Option<u64>) -> Option<f64> {
    match (cpu, capacity) {
        (Some(cpu), Some(capacity)) if capacity > 0 => Some(cpu as f64 / capacity as f64),
        _ => None,
    }
}

/// A record written after `now` is of age 0.
pub fn stale(written: u64, stint_seconds: u64, now: u64) -> bool {
    older(written, stint_seconds.saturating_mul(2), now)
}

/// Whether a record written at `written` is more than `bound` seconds
/// old at `now`. A record written after `now` is of age 0.
pub fn older(written: u64, bound: u64, now: u64) -> bool {
    now.saturating_sub(written) > bound
}

pub fn judge(health: &Health, now: u64) -> Verdict {
    let fields = match serde_json::to_value(health) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    };
    let mut report: Map<String, Value> = fields
        .into_iter()
        .map(|(key, value)| {
            let value = if value.is_null() && !key.ends_with("_error") {
                Value::from("unknown")
            } else {
                value
            };
            (key, value)
        })
        .collect();
    let stint_share = share(health.stint_cpu_usec, health.stint_capacity_usec);
    let root_share = share(health.cpu_usec, health.capacity_usec);
    report.insert(
        "share".into(),
        stint_share.map_or("unknown".into(), Value::from),
    );
    report.insert(
        "root_share".into(),
        root_share.map_or("unknown".into(), Value::from),
    );
    let stale = match (health.written, health.stint_seconds) {
        (Some(written), Some(stint))
            if written <= now && (1..=crate::assignment::SECONDS_MAX).contains(&stint) =>
        {
            Some(stale(written, stint, now))
        }
        _ => None,
    };
    report.insert("stale".into(), stale.map_or("unknown".into(), Value::from));
    // The seconds a reader would otherwise take from `written` and a clock
    // of its own, to learn for how long the runner has written no record.
    let age = health.written.and_then(|written| now.checked_sub(written));
    report.insert("age".into(), age.map_or("unknown".into(), Value::from));
    let mut critical = Vec::new();
    let mut warning = Vec::new();
    if health.format != Some(1) {
        critical.push("format unknown".to_owned());
    }
    match (health.alarm, health.root.is_some()) {
        (Some(true), _) => critical.push(ALARM.to_owned()),
        (None, true) => critical.push("alarm unknown".to_owned()),
        _ => {}
    }
    if health.held_roots.is_some_and(|held| held > 0) {
        critical.push("earlier root held".to_owned());
    }
    match health
        .phase
        .as_deref()
        .map(|name| (name, Phase::parse(name)))
    {
        Some((_, Some(phase))) if !phase.critical() => {}
        Some((name, _)) => critical.push(caused(format!("phase {name}"), health.reason.as_deref())),
        None => critical.push("phase unknown".to_owned()),
    }
    match stale {
        Some(true) => critical.push("stale".to_owned()),
        None => critical.push("stale unknown".to_owned()),
        Some(false) => {}
    }
    if health.sweep_overdue == Some(true) {
        critical.push("sweep overdue".to_owned());
    }
    let outcome = |name: &str| {
        caused(
            format!("confirmation {name}"),
            health.confirmation_reason.as_deref(),
        )
    };
    match health.confirmation.as_deref() {
        None if health.root.is_some() => critical.push("confirmation unknown".to_owned()),
        None | Some("idle" | "running") => {}
        Some(name @ ("backlog" | "failed")) => warning.push(outcome(name)),
        Some(name) => critical.push(outcome(name)),
    }
    // The two counts decide, since their quotient can round up to the floor.
    if let (Some(_), Some(cpu), Some(capacity)) = (
        stint_share,
        health.stint_cpu_usec,
        health.stint_capacity_usec,
    ) && 10 * u128::from(cpu) < 9 * u128::from(capacity)
    {
        // Its four digits are cut and not rounded, so a share below the floor never reads as the floor.
        let share = 10_000 * u128::from(cpu) / u128::from(capacity);
        warning.push(format!(
            "share 0.{share:04} below 0.9: {cpu} of {capacity} CPU microseconds"
        ));
    }
    for (name, error) in [
        ("assignment", &health.assignment_error),
        ("upload", &health.upload_error),
        ("fetch", &health.fetch_error),
        ("cleanup", &health.cleanup_error),
    ] {
        if let Some(error) = error {
            warning.push(caused(format!("{name} error"), Some(error)));
        }
    }
    let (code, verdict) = if !critical.is_empty() {
        (2, "critical")
    } else if !warning.is_empty() {
        (1, "warning")
    } else {
        (0, "ok")
    };
    report.insert("verdict".into(), verdict.into());
    report.insert(
        "reasons".into(),
        critical
            .into_iter()
            .chain(warning)
            .collect::<Vec<_>>()
            .into(),
    );
    Verdict {
        code,
        report: Value::Object(report),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy() -> Health {
        Health {
            format: Some(1),
            written: Some(1_000),
            stint_seconds: Some(100),
            phase: Some("sweeping".into()),
            alarm: Some(false),
            confirmation: Some("idle".into()),
            stint_cpu_usec: Some(95),
            stint_capacity_usec: Some(100),
            ..Health::default()
        }
    }

    #[test]
    fn each_confirmation_state_sets_its_exit_code() {
        use crate::state::Confirmation;
        for (confirmation, code) in [
            (Confirmation::Idle, 0),
            (Confirmation::Backlog(String::new()), 1),
            (Confirmation::Failed(String::new()), 1),
            (Confirmation::Held(String::new()), 2),
        ] {
            let mut health = healthy();
            health.confirmation = Some(confirmation.name().to_owned());
            assert_eq!(judge(&health, 1_100).code, code, "{confirmation:?}");
        }
    }

    #[test]
    fn a_named_root_needs_its_alarm_and_confirmation() {
        let mut health = healthy();
        health.root = Some("sim.i-0123abcd.00".into());
        assert_eq!(judge(&health, 1_100).code, 0);
        for change in [
            (|health: &mut Health| health.alarm = None) as fn(&mut Health),
            |health| health.confirmation = None,
        ] {
            let mut named = health.clone();
            change(&mut named);
            assert_eq!(judge(&named, 1_100).code, 2, "{named:?}");
        }
        let mut rootless = healthy();
        rootless.alarm = None;
        rootless.confirmation = None;
        assert_eq!(judge(&rootless, 1_100).code, 0);
    }

    #[test]
    fn each_condition_sets_its_exit_code() {
        assert_eq!(judge(&healthy(), 1_100).code, 0);
        type Change = fn(&mut Health);
        let cases: [(Change, u8); 24] = [
            (|health| health.held_roots = Some(1), 2),
            (|health| health.alarm = Some(true), 2),
            (|health| health.sweep_overdue = Some(true), 2),
            (|health| health.sweep_overdue = Some(false), 0),
            (|health| health.phase = Some("waiting".into()), 2),
            (|health| health.phase = Some("held".into()), 2),
            (|health| health.phase = Some("full".into()), 2),
            (|health| health.phase = Some("blocked".into()), 2),
            (|health| health.phase = Some("stopped".into()), 2),
            (|health| health.phase = Some("swept".into()), 2),
            (|health| health.phase = None, 2),
            (|health| health.format = Some(2), 2),
            (|health| health.written = Some(700), 2),
            (|health| health.written = Some(2_000), 2),
            (|health| health.confirmation = Some("held".into()), 2),
            (|health| health.confirmation = Some("other".into()), 2),
            (|health| health.confirmation = Some("backlog".into()), 1),
            (|health| health.confirmation = Some("failed".into()), 1),
            (|health| health.stint_cpu_usec = Some(89), 1),
            (|health| health.stint_cpu_usec = Some(90), 0),
            (|health| health.upload_error = Some("put failed".into()), 1),
            (|health| health.fetch_error = Some("get failed".into()), 1),
            (|health| health.cleanup_error = Some("busy".into()), 1),
            (
                |health| health.assignment_error = Some("current.json".into()),
                1,
            ),
        ];
        for (change, code) in cases {
            let mut health = healthy();
            change(&mut health);
            assert_eq!(judge(&health, 1_100).code, code, "{health:?}");
        }
        let mut health = healthy();
        health.phase = Some("starting".into());
        health.confirmation = Some("running".into());
        assert_eq!(judge(&health, 1_100).code, 0);
    }

    #[test]
    fn a_reason_names_the_text_its_record_holds() {
        type Change = fn(&mut Health);
        let cases: [(Change, &str); 10] = [
            (
                |health| {
                    health.phase = Some("blocked".into());
                    health.reason = Some("current.json: the object is missing".into());
                },
                "phase blocked: current.json: the object is missing",
            ),
            (
                |health| {
                    health.phase = Some("swept".into());
                    health.reason = Some("no such phase".into());
                },
                "phase swept: no such phase",
            ),
            (
                |health| health.phase = Some("waiting".into()),
                "phase waiting",
            ),
            (
                |health| {
                    health.phase = Some("held".into());
                    health.reason = Some(String::new());
                },
                "phase held",
            ),
            (
                |health| {
                    health.confirmation = Some("failed".into());
                    health.confirmation_reason = Some("confirm exited 2".into());
                },
                "confirmation failed: confirm exited 2",
            ),
            (
                |health| health.confirmation = Some("held".into()),
                "confirmation held",
            ),
            (
                |health| health.assignment_error = Some("assignment.json: refused".into()),
                "assignment error: assignment.json: refused",
            ),
            (
                |health| health.upload_error = Some("put failed".into()),
                "upload error: put failed",
            ),
            (
                |health| health.fetch_error = Some("get failed".into()),
                "fetch error: get failed",
            ),
            (
                |health| health.cleanup_error = Some("busy".into()),
                "cleanup error: busy",
            ),
        ];
        for (change, reason) in cases {
            let mut health = healthy();
            change(&mut health);
            assert_eq!(
                judge(&health, 1_100).report["reasons"],
                json!([reason]),
                "{health:?}"
            );
        }
        let mut sweeping = healthy();
        sweeping.reason = Some("an earlier pause".into());
        sweeping.confirmation_reason = Some("an earlier outcome".into());
        assert_eq!(judge(&sweeping, 1_100).report["reasons"], json!([]));
    }

    #[test]
    fn a_reason_quotes_a_long_text_up_to_its_bound_and_states_its_length() {
        let reason = |text: String| {
            let mut health = healthy();
            health.upload_error = Some(text);
            judge(&health, 1_100).report["reasons"][0].clone()
        };
        let whole = "u".repeat(CAUSE_MAX);
        assert_eq!(reason(whole.clone()), format!("upload error: {whole}"));
        assert_eq!(
            reason(format!("{whole}v")),
            format!("upload error: {whole} (cut from {} bytes)", CAUSE_MAX + 1)
        );
        let split = format!("{}\u{e9}", "u".repeat(CAUSE_MAX - 1));
        assert_eq!(
            reason(split),
            format!(
                "upload error: {} (cut from {} bytes)",
                "u".repeat(CAUSE_MAX - 1),
                CAUSE_MAX + 1
            )
        );
        let longest = reason("e".repeat(crate::health::TEXT_MAX));
        let longest = longest.as_str().expect("a reason");
        assert!(longest.len() < crate::health::TEXT_MAX, "{longest}");
    }

    #[test]
    fn a_record_is_stale_past_two_stint_lengths() {
        for (now, stale) in [
            (1_000, false),
            (1_150, false),
            (1_200, false),
            (1_201, true),
        ] {
            let verdict = judge(&healthy(), now);
            assert_eq!(verdict.report["stale"], stale, "at {now}");
            assert_eq!(verdict.code, if stale { 2 } else { 0 }, "at {now}");
            let reasons = if stale { json!(["stale"]) } else { json!([]) };
            assert_eq!(verdict.report["reasons"], reasons, "at {now}");
        }
        let verdict = judge(&healthy(), 999);
        assert_eq!(
            verdict.report["stale"], "unknown",
            "a record from the future"
        );
        assert_eq!(verdict.code, 2);
        assert_eq!(verdict.report["reasons"], json!(["stale unknown"]));
        for change in [
            (|health: &mut Health| health.written = None) as fn(&mut Health),
            |health| health.stint_seconds = None,
            |health| health.stint_seconds = Some(0),
            |health| health.stint_seconds = Some(crate::assignment::SECONDS_MAX + 1),
            |health| health.stint_seconds = Some(u64::MAX),
        ] {
            let mut health = healthy();
            change(&mut health);
            let verdict = judge(&health, 1_100);
            assert_eq!(verdict.report["stale"], "unknown");
            assert_eq!(verdict.code, 2);
            assert_eq!(verdict.report["reasons"], json!(["stale unknown"]));
        }
    }

    /// `age` is the whole seconds from the record's `written` to the
    /// clock's second, whatever the stint length says, and `unknown` for a
    /// record written ahead of the clock or with no `written`.
    #[test]
    fn the_age_is_the_seconds_since_the_record_was_written() {
        for (now, age) in [
            (1_000, json!(0)),
            (1_201, json!(201)),
            (999, json!("unknown")),
        ] {
            assert_eq!(judge(&healthy(), now).report["age"], age, "at {now}");
        }
        let mut health = healthy();
        health.stint_seconds = None;
        assert_eq!(
            judge(&health, 1_100).report["age"],
            100,
            "a record with no stint length"
        );
        health.written = None;
        assert_eq!(judge(&health, 1_100).report["age"], "unknown");
    }

    /// The local reader refuses the positional array of a healthy record,
    /// as the report does.
    #[test]
    fn a_record_that_is_no_json_object_reads_unknown() {
        let dir = crate::file::scratch("status-array");
        std::fs::write(
            crate::health::path(&dir),
            crate::health::positional(&healthy()),
        )
        .expect("an array record");
        let verdict = status(&dir, || 1_000);
        assert_eq!(verdict.code, 2);
        assert_eq!(verdict.report["verdict"], "unknown");
        assert_eq!(
            verdict.report["error"],
            format!("{} is not a JSON object", dir.join("health.json").display())
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// A runner can replace the record between the two reads of `status`, its clock and its record. The
    /// clock here stands at second 1000, at which the record was written, and the runner's next record,
    /// of second 1001, lands as the clock is read. A reader that takes the clock ahead of the record
    /// reads that one and rates a healthy runner by a record from the future.
    #[test]
    fn a_record_that_the_runner_replaces_during_the_read_is_no_record_from_the_future() {
        let dir = crate::file::scratch("status-replaced");
        let save = |written: u64| {
            let mut health = healthy();
            health.written = Some(written);
            crate::health::save(&dir, &health).expect("the record is saved");
        };
        save(1_000);
        let verdict = status(&dir, || {
            save(1_001);
            1_000
        });
        assert_eq!(verdict.code, 0, "{:#}", verdict.report);
        assert_eq!(
            (&verdict.report["age"], &verdict.report["stale"]),
            (&json!(0), &json!(false))
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// The warning on a stint's share is exact at its floor. Two counts of 1,024 CPUs over about ninety
    /// days stand here, each inside the bounds of a stint: the first is nine tenths of its capacity,
    /// and the second adds two microseconds of the clock, 2,048 of capacity, and 1,843 of CPU time, a
    /// fifth of one short of nine tenths. Both counts and nine tenths round to one `f64`. The third is nine
    /// tenths again, and its quotient in `f64` falls below them: its CPU time rounds down there and its
    /// capacity stands. The fourth is one microsecond of CPU time short of the third.
    #[test]
    fn a_measured_share_just_below_nine_tenths_still_warns() {
        let (cpu, capacity) = (7_200_000_000_000_000_u64, 8_000_000_000_000_000_u64);
        let equal = (10_800_000_000_000_009_u64, 12_000_000_000_000_010_u64);
        assert!(
            (equal.0 as f64) / (equal.1 as f64) < 0.9,
            "the division warns"
        );
        for (cpu, capacity, code) in [
            (cpu, capacity, 0),
            (cpu + 1_843, capacity + 2_048, 1),
            (equal.0, equal.1, 0),
            (equal.0 - 1, equal.1, 1),
        ] {
            assert_eq!(10 * cpu < 9 * capacity, code == 1, "{cpu} of {capacity}");
            let mut health = healthy();
            health.stint_cpu_usec = Some(cpu);
            health.stint_capacity_usec = Some(capacity);
            let verdict = judge(&health, 1_100);
            assert_eq!(verdict.code, code, "{:#}", verdict.report);
            let told = format!("share 0.8999 below 0.9: {cpu} of {capacity} CPU microseconds");
            let reasons = verdict.report["reasons"].as_array().expect("reasons");
            assert_eq!(reasons.contains(&told.into()), code == 1, "{reasons:?}");
        }
    }

    #[test]
    fn a_missing_field_prints_unknown() {
        let mut health = healthy();
        health.build = None;
        health.stint_capacity_usec = None;
        let verdict = judge(&health, 1_100);
        assert_eq!(verdict.report["build"], "unknown");
        assert_eq!(verdict.report["share"], "unknown");
        assert_eq!(verdict.code, 0);
    }
}
