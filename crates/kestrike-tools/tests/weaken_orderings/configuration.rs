//! The run records the projection of Cargo's merged configuration. For a failed read it reports
//! Cargo's exit code and withholds Cargo's standard error, which can quote a configuration value.

use std::fs;
use std::path::{Path, PathBuf};

use super::fixture::*;
use crate::planted_support::{WORD, holding, note, token, url};

/// `records` returns the text of each `cargo-config.json` in a directory of `evidence` that the
/// run named for a configuration read, sorted by directory name.
fn records(evidence: &Path) -> Vec<(String, String)> {
    let mut directories: Vec<PathBuf> = fs::read_dir(evidence)
        .expect("the evidence lists")
        .map(|entry| entry.expect("the entry is listed").path())
        .collect();
    directories.sort();
    directories
        .iter()
        .filter_map(|directory| {
            let name = directory.file_name()?.to_str()?.to_owned();
            if !name.contains("-config-") {
                return None;
            }
            let text = fs::read_to_string(directory.join("cargo-config.json")).ok()?;
            Some((name, text))
        })
        .collect()
}

fn planted_config() -> String {
    format!(
        r#"{{"registry":{{"token":"{}"}},"registries":{{"internal":{{"token":"{}"}}}},"http":{{"proxy":"{}"}},"env":{{"OTHER":"{}"}}}}"#,
        token("registry"),
        token("internal"),
        url("http", "alice", "proxy.example:3128"),
        token("env")
    )
}

#[test]
fn a_token_and_a_credentialed_proxy_of_the_merged_configuration_reach_no_evidence_of_a_run() {
    let fixture = Fixture::new("planted-config");
    fixture.commit();
    let (config, note) = (planted_config(), note());
    let work = fixture.work("planted");
    let ran = fixture.run_with(
        &[JOIN_ROW],
        Opts {
            work: Some(work.clone()),
            env: env(&[
                ("STUB_CONFIG", &config),
                ("STUB_CONFIG_KERNELS", &config),
                ("STUB_CONFIG_ERR", &note),
            ]),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    let evidence = work.join("evidence");
    let projection = "{\"env\":{\"OTHER\":null}}\n".to_owned();
    assert_eq!(
        records(&evidence),
        [
            ("001-config-copy".to_owned(), projection.clone()),
            ("002-config-kernels".to_owned(), projection),
        ]
    );
    assert_eq!(holding(&evidence, WORD), Vec::<PathBuf>::new());
    assert!(!ran.stdout.contains(WORD), "{}", ran.stdout);
    assert!(!ran.stderr.contains(WORD), "{}", ran.stderr);
}

#[test]
fn a_failed_read_of_the_configuration_states_cargo_s_exit_and_none_of_its_output() {
    let fixture = Fixture::new("failed-config");
    fixture.commit();
    let config = planted_config();
    let error = format!(
        "error: could not load Cargo configuration\ntoken = \"{}\"\n{}",
        token("broken"),
        note()
    );
    let work = fixture.work("failed");
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(work.clone()),
            env: env(&[
                ("STUB_CONFIG", &config),
                ("STUB_CONFIG_ERR", &error),
                ("STUB_CONFIG_EXIT", "101"),
            ]),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(
        ran.stderr.contains(
            " exited 101; its standard error is withheld, since it can quote a configuration value\n"
        ),
        "{}",
        ran.stderr
    );
    let evidence = work.join("evidence");
    assert_eq!(records(&evidence), Vec::<(String, String)>::new());
    assert_eq!(holding(&evidence, WORD), Vec::<PathBuf>::new());
    assert!(!ran.stdout.contains(WORD), "{}", ran.stdout);
    assert!(!ran.stderr.contains(WORD), "{}", ran.stderr);
    assert!(ran.report.is_none());
}
