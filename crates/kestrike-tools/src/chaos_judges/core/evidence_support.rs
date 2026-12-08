//! This module provides Linux tests with a scratch run directory and a complete record for one scenario
//! row.

#![cfg(target_os = "linux")]

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::PathBuf;

use super::{Code, Evidence, Verdict, parse, row_digest};
use crate::json::{Object, Text, Value};
use crate::paths::tests::Scratch;

pub(crate) fn value(document: &str) -> Value {
    parse(document.as_bytes()).expect("the case's document parses")
}

pub(crate) fn object(document: &str) -> Object {
    match value(document) {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

/// `told` is the code and the detail of a verdict, for a comparison with a whole sentence.
pub(crate) fn told(verdict: &Verdict) -> (Code, String) {
    (verdict.code(), verdict.detail().to_string())
}

/// A scenario row of one cluster profile with one count and every minimum a core judge reads.
pub(crate) fn scenario() -> Object {
    object(
        r#"{"id": "s-one", "load": {"reference": "alpha; one profile", "workers": 2, "batch_s": 5,
            "for_s": 10, "count_restarts": 3}, "deadline_s": 900, "invariants": ["i-one"],
            "fault": {"kind": "none"}, "reach": {},
            "load_delivery": {"min_passes_per_profile": 1, "min_covered_per_profile": 1,
                              "min_caught_per_profile": 1}, "status": "enrolled"}"#,
    )
}

/// `merged` sets each member of `changes` in `base`, object into object at every depth; a `null` change
/// removes its member.
pub(crate) fn merged(base: &Object, changes: &Object) -> Object {
    let mut result = base.clone();
    for (key, change) in changes.iter() {
        let name = key.to_str().expect("a case's member name is UTF-8");
        match (result.get(name), change) {
            (_, Value::Null) => drop(result.remove(name)),
            (Some(Value::Object(inner)), Value::Object(change)) => {
                let inner = merged(inner, change);
                result.insert(name, Value::Object(inner));
            }
            _ => result.insert(name, change.clone()),
        }
    }
    result
}

/// `sweep` is the evidence of a sound sweep of [`scenario`] with `record` and `status` merged into its
/// record and status, and a history line for `alpha` and for each profile of `more` with its next run.
pub(crate) fn sweep(record: &str, status: &str, more: &[(&str, u64)]) -> (Run, Evidence) {
    let run = Run::new("r-one");
    let status = merged(&run.status(), &object(status));
    let mut history = run.history("alpha", 8);
    for (profile, next) in more {
        history.push_str(&run.history(profile, *next));
    }
    run.fill(&status, &history, "", r#"{"findings": []}"#);
    let evidence = run.opened(&merged(&run.record(), &object(record)));
    (run, evidence)
}

/// The record and status changes of a control run of [`scenario`] that swept its defect `d-one` four
/// times, caught three times, behind `alpha`.
pub(crate) const CONTROL: (&str, &str) = (
    r#"{"mode": "control", "defect": "d-one", "profiles": ["alpha", "d-one"],
        "runs": {"d-one": {"first": 0, "next": 4}},
        "listing": {"d-one": {"class": "control", "cluster": false, "fails": null}},
        "commands": {"sweep": ["/c", "sweep", "--root", "/roots/r", "--archive", "/a", "--campaign",
            "r-one", "--profiles", "alpha,d-one", "--workers", "2", "--batch", "5", "--for", "10",
            "--set", "restarts=3"]}}"#,
    r#"{"profiles": {"d-one": {"control": true, "runs": 4, "caught": 3, "missed": 0, "replays": 2,
            "next": 4, "suspects": 0, "suspect_keys": {}, "uncredited": {"no effect": 1},
            "caught_rules": {"the rule": 3}}},
        "controls": {"profiles": 1, "runs": 4, "caught": 3, "no_effect": 1}}"#,
);

/// A run directory `<scratch>/<id>` that the case fills, removed with its scratch directory.
pub(crate) struct Run {
    scratch: Scratch,
    pub(crate) id: String,
}

impl Run {
    pub(crate) fn new(id: &str) -> Self {
        let scratch = Scratch::new("chaos-judges-evidence");
        fs::create_dir(scratch.0.join(id)).expect("the run directory is new");
        Self {
            scratch,
            id: id.to_owned(),
        }
    }

    pub(crate) fn directory(&self) -> PathBuf {
        self.scratch.0.join(&self.id)
    }

    pub(crate) fn beside(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    pub(crate) fn write(&self, name: &str, bytes: &[u8]) {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(self.directory().join(name))
            .and_then(|mut file| file.write_all(bytes))
            .expect("the evidence file is new");
    }

    /// `record` is a live run's complete record of [`scenario`] under this run's id.
    pub(crate) fn record(&self) -> Object {
        let digest = "a".repeat(64);
        let mut record = object(
            r#"{"schema": 1, "scenario": "s-one", "mode": "live", "defect": "",
                "harness": {"harness": "h"}, "started": "2026-11-20T22:58:00Z",
                "counts": {"restarts": 3}, "profiles": ["alpha"], "complete": true,
                "deadline_fired": false, "signal": null, "sweep_exit": 0, "listing_exit": 0,
                "status_exit": 0, "confirm_exit": 0, "findings_exit": 0,
                "confirm_dispatch": "queue_empty", "workers": 2, "batch_s": 5, "for_s": 10,
                "deadline_s": 900, "sweep_elapsed_s": 10.5, "root": "/roots/r", "archive": "/a",
                "restored": {"left_a_process": 0, "archive_verified": true, "cause": null},
                "runs": {"alpha": {"first": 0, "next": 8}},
                "listing": {"alpha": {"class": "cluster", "cluster": true, "fails": null}}}"#,
        );
        let text = |text: &str| Value::String(Text::from(text));
        for key in ["run_id", "campaign"] {
            record.insert(key, text(&self.id));
        }
        for key in ["system_build", "root_build", "archive_build_after"] {
            record.insert(key, text(&digest));
        }
        record.insert("scenario_row", text(&row_digest(&scenario())));
        let binary = format!(
            r#"{{"sha256": "{digest}", "sha256_after": "{digest}", "source_sha256_after": "{digest}"}}"#
        );
        record.insert("campaign_binary", value(&binary));
        let sweep = format!(
            r#"["/c", "sweep", "--root", "/roots/r", "--archive", "/a", "--campaign", "{}",
                "--profiles", "alpha", "--workers", "2", "--batch", "5", "--for", "10",
                "--set", "restarts=3"]"#,
            self.id
        );
        record.insert("commands", value(&format!(r#"{{"sweep": {sweep}}}"#)));
        record
    }

    /// `record_with` is [`Run::record`] with each member of `changes` inserted as given, `null` included.
    pub(crate) fn record_with(&self, changes: &str) -> Object {
        let mut record = self.record();
        for (key, change) in object(changes).into_members() {
            record.insert(key, change);
        }
        record
    }

    /// `record_less` is [`Run::record`] without the member `key`.
    pub(crate) fn record_less(&self, key: &str) -> Object {
        let mut record = self.record();
        drop(record.remove(key));
        record
    }

    /// `status` is the status of a sweep of [`scenario`] whose eight runs of `alpha` passed covered.
    pub(crate) fn status(&self) -> Object {
        let mut status = object(
            r#"{"counts": {"restarts": 3},
                "profiles": {"alpha": {"control": false, "runs": 8, "pass": 8, "covered": 8,
                    "caught": 0, "replays": 1, "missed": 0, "next": 8, "suspects": 0,
                    "suspect_keys": {}, "uncredited": {}, "reached": {}}},
                "controls": {"profiles": 0, "runs": 0, "caught": 0, "missed": 0, "no_effect": 0,
                             "other": 0}}"#,
        );
        status.insert("campaign", Value::String(Text::from(self.id.as_str())));
        status
    }

    /// `history` is the history line of `profile` for [`Run::record`], with a line feed.
    pub(crate) fn history(&self, profile: &str, next: impl std::fmt::Display) -> String {
        format!(
            r#"{{"profile": "{profile}", "campaign": "{}", "counts": {{"restarts": 3}}, "build": "{}", "runs": {{"first": 0, "next": {next}}}}}
"#,
            self.id,
            "a".repeat(64)
        )
    }

    /// `suspect` is a suspect line of this campaign, build and counts, with a line feed.
    pub(crate) fn suspect(&self, profile: &str, key: &str, class: &str, run: u64) -> String {
        format!(
            r#"{{"key": "{key}", "profile": "{profile}", "class": "{class}", "run": {run}, "seed": 5, "campaign": "{}", "build": "{}", "counts": {{"restarts": 3}}}}
"#,
            self.id,
            "a".repeat(64)
        )
    }

    /// `fill` writes the copies of a sweep beside the record: the status, the history, the suspects and
    /// a findings document.
    pub(crate) fn fill(&self, status: &Object, history: &str, suspects: &str, findings: &str) {
        let status = crate::json::line(&Value::Object(status.clone()));
        self.write("sweep-status.json", status.as_bytes());
        self.write("history.jsonl", history.as_bytes());
        self.write("suspects.jsonl", suspects.as_bytes());
        self.write("findings.json", findings.as_bytes());
    }

    pub(crate) fn write_record(&self, record: &Object) {
        let text = crate::json::line(&Value::Object(record.clone()));
        self.write("run.json", text.as_bytes());
    }

    pub(crate) fn open(&self) -> Result<Evidence, Verdict> {
        Evidence::open(&self.directory())
    }

    pub(crate) fn opened(&self, record: &Object) -> Evidence {
        self.write_record(record);
        self.open().expect("the run directory opens")
    }
}
