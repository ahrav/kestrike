//! The unit file of the owner's supervisor, `kestrike-owner@.service`, read as text: its restart settings, its
//! stop settings, its limits and its one command line. The supervisor restarts an ended owner by its own policy,
//! and the unit restarts an ended supervisor, so a setting that limits the unit's starts would end the retries
//! the policy never ends.

/// The cases stand in a module of their own, so the test inventory names them as cases the target must hold.
mod unit {
    use std::collections::BTreeMap;

    /// The unit file, as the tree holds it beside the binary's crate.
    const UNIT: &str = include_str!("../kestrike-owner@.service");

    /// The settings the unit holds, each once: its section, its key and its value.
    const SETTINGS: [(&str, &str, &str); 13] = [
        ("Unit", "StartLimitIntervalSec", "0"),
        ("Service", "Type", "exec"),
        (
            "Service",
            "ExecStart",
            "/usr/local/bin/kestrike-owner supervise --config /etc/kestrike-owner/%i.conf",
        ),
        ("Service", "Restart", "always"),
        ("Service", "RestartSec", "1"),
        ("Service", "RestartPreventExitStatus", "2 9"),
        ("Service", "KillMode", "control-group"),
        ("Service", "KillSignal", "SIGTERM"),
        ("Service", "TimeoutStopSec", "150"),
        ("Service", "OOMPolicy", "continue"),
        ("Service", "LimitMEMLOCK", "infinity"),
        ("Service", "LimitCORE", "1"),
        ("Service", "UMask", "0077"),
    ];

    /// The keys that describe the unit and place it among the host's units, which state no setting of the
    /// supervisor: the unit holds these and the keys of [`SETTINGS`], and no other key.
    const DESCRIPTIVE: [(&str, &str); 4] = [
        ("Unit", "Description"),
        ("Unit", "Wants"),
        ("Unit", "After"),
        ("Install", "WantedBy"),
    ];

    /// The stop budget uses each stage's bound from its defining source.
    const TENURE: &str = include_str!("../src/bin/kestrike-owner/run/tenure.rs");
    const STAGE: &str = include_str!("../src/bin/kestrike-owner/run/stage.rs");
    const LINES: &str = include_str!("../src/bin/kestrike-owner/run/lines.rs");
    const SUPERVISE: &str = include_str!("../src/bin/kestrike-owner/supervise.rs");
    const PLAN: &str = include_str!("../../kestrike/src/host/plan.rs");

    /// Exactly one trimmed line in `source` must match `opens` and `closes` and contain a `u64` between them
    /// after underscore removal.
    fn stated(source: &str, opens: &str, closes: &str) -> u64 {
        let between = |line: &str| {
            let rest = line.trim().strip_prefix(opens)?;
            rest.strip_suffix(closes).map(str::to_owned)
        };
        let mut found = source.lines().filter_map(between);
        let (Some(number), None) = (found.next(), found.next()) else {
            panic!("`{opens}` opens one line of its source");
        };
        let number = number.replace('_', "");
        number.parse().expect("a whole number")
    }

    fn stages_s() -> u64 {
        let seconds = "Duration::from_secs(";
        let teardown_us = stated(TENURE, "const PATIENCE_US: u64 = ", ";");
        assert_eq!(teardown_us % 1_000_000, 0, "whole seconds");
        let controller = stated(
            STAGE,
            &format!("const PATIENCE: Duration = {seconds}"),
            ");",
        );
        let release = stated(PLAN, &format!("teardown: {seconds}"), "),");
        let drain = format!("pub(crate) const DRAIN: Duration = {seconds}");
        let lines = stated(LINES, &drain, ");");
        let supervisor = stated(
            SUPERVISE,
            &format!("const DRAIN: Duration = {seconds}"),
            ");",
        );
        teardown_us / 1_000_000 + controller + release + 2 * lines + supervisor
    }

    /// Each setting of `unit` by its section and key, with every value the key is given. A line is a section
    /// header, a setting, a comment or blank.
    fn settings(unit: &str) -> BTreeMap<(String, String), Vec<String>> {
        let mut found = BTreeMap::<_, Vec<String>>::new();
        let mut section = String::new();
        for line in unit.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some(header) = line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
            {
                section = header.to_owned();
                continue;
            }
            let (key, value) = line.split_once('=').expect("a setting holds `=`");
            let key = (section.clone(), key.trim().to_owned());
            found.entry(key).or_default().push(value.trim().to_owned());
        }
        found
    }

    /// `judged` requires each `SETTINGS` entry exactly once with its listed value, flags every extra key outside
    /// [`DESCRIPTIVE`], and requires a stop timeout above the combined stop-stage bound.
    fn judged(unit: &str) -> Vec<String> {
        let found = settings(unit);
        let mut findings = Vec::new();
        for (section, key, value) in SETTINGS {
            let given = found.get(&(section.to_owned(), key.to_owned()));
            if given.map(Vec::as_slice) != Some(&[value.to_owned()]) {
                findings.push(format!(
                    "[{section}] {key} is {given:?}, where the unit states {value}"
                ));
            }
        }
        for (section, key) in found.keys() {
            let pair = (section.as_str(), key.as_str());
            let listed = |(section, key, _): &(&str, &str, &str)| (*section, *key) == pair;
            if !SETTINGS.iter().any(listed) && !DESCRIPTIVE.contains(&pair) {
                findings.push(format!(
                    "[{section}] holds {key}, which the unit leaves out"
                ));
            }
        }
        let stop = found.get(&("Service".to_owned(), "TimeoutStopSec".to_owned()));
        let seconds = |given: &Vec<String>| match &given[..] {
            [value] => value.parse::<u64>().ok(),
            _ => None,
        };
        let seconds = stop.and_then(seconds);
        let stages = stages_s();
        if !seconds.is_some_and(|seconds| seconds > stages) {
            findings.push(format!(
                "the stop timeout is not above the {stages} s that the bounds of a stop's stages sum to"
            ));
        }
        findings
    }

    /// The unit holds each of its settings once with the stated value: it starts the supervisor directly,
    /// restarts it after every end but the two statuses that wait for an operator, a second apart and with no
    /// limit on its starts; a stop sends SIGTERM to the control group, and the 150 s stop timeout exceeds the
    /// 126 s stage bound; the memory lock is unlimited and the core limit is 1 byte. It is a template, one instance a
    /// volume, whose command line names the instance's configuration file, and it gives its processes no
    /// environment.
    #[test]
    fn the_unit_file_holds_the_supervisor_s_settings_and_no_limit_on_its_starts() {
        assert_eq!(judged(UNIT), Vec::<String>::new());
        assert_eq!(
            stages_s(),
            30 + 30 + 60 + 2 + 2 + 2,
            "the owner's teardown, the controller's proven stop, the dataplane's release, the owner's two line \
             handoffs and the supervisor's"
        );
        let found = settings(UNIT);
        let sections: Vec<&str> = found.keys().map(|(section, _)| section.as_str()).collect();
        assert!(
            sections
                .iter()
                .all(|section| ["Unit", "Service", "Install"].contains(section))
        );
        let command = &found[&("Service".to_owned(), "ExecStart".to_owned())][0];
        assert_eq!(command.matches("%i").count(), 1, "{command}");
        assert!(
            !UNIT.contains("RUSTFLAGS") && !UNIT.contains("--cfg"),
            "the unit sets no cfg"
        );
    }

    /// `judged` reports both findings at 126 s because the timeout must strictly exceed the stage bound.
    #[test]
    fn control_a_unit_with_a_start_limit_fails_the_supervisor_s_settings() {
        for added in [
            "TimeoutSec=90",
            "RuntimeMaxSec=86400",
            "StartLimitInterval=10",
        ] {
            let gained = UNIT.replace("[Service]\n", &format!("[Service]\n{added}\n"));
            assert_ne!(gained, UNIT);
            let key = added.split('=').next().expect("a key");
            let finding = format!("[Service] holds {key}, which the unit leaves out");
            assert_eq!(judged(&gained), [finding]);
        }
        let limited = UNIT.replace(
            "StartLimitIntervalSec=0",
            "StartLimitIntervalSec=10\nStartLimitBurst=5",
        );
        assert_ne!(limited, UNIT);
        let findings = [
            "[Unit] StartLimitIntervalSec is Some([\"10\"]), where the unit states 0",
            "[Unit] holds StartLimitBurst, which the unit leaves out",
        ];
        assert_eq!(judged(&limited), findings);
        let short = UNIT.replace("TimeoutStopSec=150", "TimeoutStopSec=126");
        let findings = [
            "[Service] TimeoutStopSec is Some([\"126\"]), where the unit states 150",
            "the stop timeout is not above the 126 s that the bounds of a stop's stages sum to",
        ];
        assert_eq!(judged(&short), findings);
        let first = UNIT.replace("TimeoutStopSec=150", "TimeoutStopSec=40");
        let findings = [
            "[Service] TimeoutStopSec is Some([\"40\"]), where the unit states 150",
            "the stop timeout is not above the 126 s that the bounds of a stop's stages sum to",
        ];
        assert_eq!(judged(&first), findings);
        let stopped = UNIT.replace("OOMPolicy=continue", "OOMPolicy=stop");
        let finding = "[Service] OOMPolicy is Some([\"stop\"]), where the unit states continue";
        assert_eq!(judged(&stopped), [finding]);
        let unstated = UNIT.replace("OOMPolicy=continue\n", "");
        let finding = "[Service] OOMPolicy is None, where the unit states continue";
        assert_eq!(judged(&unstated), [finding]);
        let post = "ExecStopPost=/usr/local/bin/kestrike-owner release --config /etc/kestrike-owner/%i.conf";
        let removing = UNIT.replace("[Service]\n", &format!("[Service]\n{post}\n"));
        let finding = "[Service] holds ExecStopPost, which the unit leaves out";
        assert_eq!(judged(&removing), [finding]);
    }
}
