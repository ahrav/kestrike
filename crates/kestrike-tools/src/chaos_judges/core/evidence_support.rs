//! This module provides Linux tests with a scratch run directory and a complete record for one scenario
//! row.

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
