use super::{ADMITTED_TARGET, NotTable, projected, shapes_as_variable, shaping};
use crate::json::{Object, Value, parse, text_sorted};

const LSE: &str = r#"{"cfg(target_arch = \"aarch64\")":{"rustdocflags":["-C","target-feature=+lse"],"rustflags":["-C","target-feature=+lse"]}}"#;

/// [`WORD`] marks credential data in the projection test, and `hidden` marks its key names.
const WORD: &str = "marigold";

/// [`WORD`] is the password of the URL's authority; `rest` is the host and everything behind it.
fn url(scheme: &str, user: &str, rest: &str) -> String {
    [scheme, "://", user, ":", WORD, "@", rest].concat()
}

fn holding_planted() -> String {
    format!(
        r#"{{
  "registry": {{"token": "{registry}", "hidden-default": "internal"}},
  "registries": {{"hidden-internal": {{"token": "{internal}", "index": "{index}"}}}},
  "http": {{"proxy": "{proxy}"}},
  "net": {{"hidden-retry": 3}},
  "alias": {{"kani": ["kani", "--token", "{alias}"], "hidden-b": "build --token {WORD}"}},
  "build": {{"jobs": 3, "rustc-wrapper": "/opt/{WORD}/wrapper", "rustflags": ["--cfg", "{WORD}"], "hidden-key": 1}},
  "env": {{"CARGO_REGISTRY_TOKEN": "{env}", "OTHER": {{"value": "{WORD}-other", "force": true}}}},
  "source": {{"hidden-mirror": {{"registry": "{mirror}"}}}},
  "patch": {{"{git}": {{"hidden-crate": {{"path": "/{WORD}"}}}}}},
  "paths": ["/home/{WORD}/override"],
  "profile": {{"dev": {{"hidden-level": 3}}}},
  "unstable": {{"hidden-flag": true}},
  "resolver": {{"lockfile-path": "/{WORD}/hidden.lock"}},
  "target": {{"hidden-triple": {{"linker": "/opt/{WORD}/ld", "runner": "run --key {WORD}"}}}},
  "host": {{"linker": "/opt/{WORD}/host-ld", "hidden-host-triple": {{"runner": "run --key {WORD}"}}}},
  "target-applies-to-host": false
}}"#,
        registry = format_args!("{WORD}-registry-token"),
        internal = format_args!("{WORD}-internal"),
        alias = format_args!("{WORD}-alias"),
        env = format_args!("{WORD}-env"),
        index = url("https", "user", "registry.example/index"),
        proxy = url("http", "alice", "proxy.example:3128"),
        mirror = url("https", "user", "mirror.example/index"),
        git = url("https", "user", "git.example/repo"),
    )
}

fn object(text: &str) -> Object {
    match parse(text).expect("the case's configuration is JSON") {
        Value::Object(object) => object,
        other => panic!("a table, where the case holds {other:?}"),
    }
}

fn written(config: &Object) -> String {
    text_sorted(&Value::Object(
        projected(config).expect("the configuration projects"),
    ))
}

#[test]
fn the_projection_of_a_configuration_with_a_token_and_a_credentialed_proxy_holds_neither() {
    let projection = written(&object(&holding_planted()));
    assert_eq!(
        projection,
        concat!(
            r#"{"alias":{"kani":null},"build":{"rustc-wrapper":null,"rustflags":null},"#,
            r#""env":{"CARGO_REGISTRY_TOKEN":null,"OTHER":null},"host":null,"patch":null,"#,
            r#""paths":null,"profile":null,"resolver":null,"source":null,"target":null,"#,
            r#""target-applies-to-host":null,"unstable":null}"#
        )
    );
    for planted in [WORD, "hidden", "alice", "proxy.example", "3128"] {
        assert!(
            !projection.contains(planted),
            "{planted} reached {projection}"
        );
    }
}

#[test]
fn the_projection_keeps_the_alias_of_each_subcommand_a_lane_starts_and_no_other_alias() {
    let rows = [
        (
            r#"{"alias":{"kani":"kani --x","miri":["test","--x"],"b":"build","miri-x":"test"}}"#,
            r#"{"alias":{"kani":null,"miri":null}}"#,
        ),
        (r#"{"alias":{"miri":"test"}}"#, r#"{"alias":{"miri":null}}"#),
        (r#"{"alias":{"b":"build","MIRI":"test"}}"#, "{}"),
    ];
    for (config, projection) in rows {
        assert_eq!(written(&object(config)), projection, "{config}");
    }
}

#[test]
fn shaping_names_the_same_entries_for_a_configuration_and_its_projection() {
    let lse = format!(r#"{{"target":{LSE},"build":{{"jobs":2}},"env":{{"OTHER":"x"}}}}"#);
    let planted = holding_planted();
    let rows: [(&str, &[&str]); 9] = [
        ("{}", &[]),
        (&lse, &[]),
        (
            &planted,
            &[
                "profile",
                "target",
                "unstable",
                "patch",
                "source",
                "paths",
                "resolver",
                "host",
                "target-applies-to-host",
                "build.rustc-wrapper",
                "build.rustflags",
                "env.CARGO_REGISTRY_TOKEN",
            ],
        ),
        (r#"{"paths":[]}"#, &["paths"]),
        (
            r#"{"resolver":{"incompatible-rust-versions":"fallback"}}"#,
            &["resolver"],
        ),
        (
            r#"{"env":{"CARGO_\udc80":"x","CARGO__A":"y"}}"#,
            &["env.CARGO__A", "env.CARGO_\\udc80"],
        ),
        (
            r#"{"build":{"target-dir":"x","rustc":"r","dep-info-basedir":"d","build-dir":"b","target":"t"}}"#,
            &[
                "build.rustc",
                "build.target",
                "build.target-dir",
                "build.build-dir",
                "build.dep-info-basedir",
            ],
        ),
        (
            r#"{"env":{"RUSTFLAGS":"x","OTHER":"y","CARGO_HOME":"z","CASE":"c"}}"#,
            &["env.CARGO_HOME", "env.CASE", "env.RUSTFLAGS"],
        ),
        (
            r#"{"target":{"x":{}},"registry":{"token":"t"}}"#,
            &["target"],
        ),
    ];
    for (text, entries) in rows {
        let config = object(text);
        let projection = projected(&config).expect("the configuration projects");
        let entries: Vec<String> = entries.iter().map(|&entry| entry.to_owned()).collect();
        assert_eq!(shaping(&config), Ok(entries.clone()), "{text}");
        assert_eq!(shaping(&projection), Ok(entries), "{text}");
        assert_eq!(
            projected(&projection),
            Ok(projection.clone()),
            "the projection of {text} projects to itself"
        );
    }
}

#[test]
fn the_admitted_target_is_kept_and_every_other_target_is_withheld() {
    let reordered = r#"{"target":{"cfg(target_arch = \"aarch64\")":{"rustflags":["-C","target-feature=+lse"],"rustdocflags":["-C","target-feature=+lse"]}}}"#;
    assert_eq!(
        written(&object(reordered)),
        format!(r#"{{"target":{LSE}}}"#)
    );
    assert_eq!(
        projected(&object(reordered))
            .expect("the configuration projects")
            .get("target"),
        Some(&*ADMITTED_TARGET)
    );
    let linker = reordered.replace(
        r#""rustflags""#,
        r#""linker":"/opt/marigold/ld","rustflags""#,
    );
    assert_eq!(written(&object(&linker)), r#"{"target":null}"#);
}

/// Cargo prints a `[host]` table and a `[host.<triple>]` table under the one key `host`, and
/// `target-applies-to-host` as a boolean beside it.
#[test]
fn a_host_table_of_either_form_and_the_host_switch_are_named_and_projected_as_null() {
    let plain = r#"{"host":{"linker":"/opt/marigold/ld","rustflags":["--cfg","marigold"]}}"#;
    let triple = r#"{"host":{"aarch64-unknown-linux-gnu":{"linker":"/opt/marigold/ld","runner":"run --key marigold"}}}"#;
    let both = r#"{"host":{"marigold-triple":{"runner":"marigold"},"linker":"marigold"},"target-applies-to-host":false}"#;
    let beside = format!(r#"{{"target":{LSE},"host":{{"rustflags":["-C","marigold"]}}}}"#);
    let host = r#"{"host":null}"#.to_owned();
    let switch = r#"{"target-applies-to-host":null}"#.to_owned();
    let rows: [(&str, &[&str], String); 7] = [
        (plain, &["host"], host.clone()),
        (triple, &["host"], host.clone()),
        (r#"{"host":{}}"#, &["host"], host),
        (
            r#"{"target-applies-to-host":false}"#,
            &["target-applies-to-host"],
            switch.clone(),
        ),
        (
            r#"{"target-applies-to-host":true}"#,
            &["target-applies-to-host"],
            switch,
        ),
        (
            both,
            &["host", "target-applies-to-host"],
            r#"{"host":null,"target-applies-to-host":null}"#.to_owned(),
        ),
        (
            &beside,
            &["host"],
            format!(r#"{{"host":null,"target":{LSE}}}"#),
        ),
    ];
    for (text, entries, projection) in rows {
        let config = object(text);
        let entries: Vec<String> = entries.iter().map(|&entry| entry.to_owned()).collect();
        assert_eq!(shaping(&config), Ok(entries.clone()), "{text}");
        assert_eq!(written(&config), projection, "{text}");
        assert!(!projection.contains(WORD), "{WORD} reached {projection}");
        let kept = projected(&config).expect("the configuration projects");
        assert_eq!(shaping(&kept), Ok(entries), "{text}");
    }
    let lse = object(&format!(r#"{{"target":{LSE}}}"#));
    assert_eq!(shaping(&lse), Ok(Vec::new()));
    assert_eq!(written(&lse), format!(r#"{{"target":{LSE}}}"#));
}

#[test]
fn a_build_env_or_alias_that_is_no_table_is_named_in_that_order() {
    let rows = [
        (r#"{"build":[1],"env":"x","alias":2}"#, "build", "build"),
        (r#"{"env":"x","alias":2}"#, "env", "env"),
        (r#"{"env":null}"#, "env", "env"),
        (r#"{"alias":"kani"}"#, "", "alias"),
    ];
    for (text, shaped, kept) in rows {
        let config = object(text);
        let expected = if shaped.is_empty() {
            Ok(Vec::new())
        } else {
            Err(NotTable(shaped))
        };
        assert_eq!(shaping(&config), expected, "{text}");
        assert_eq!(projected(&config), Err(NotTable(kept)), "{text}");
    }
}

#[test]
fn the_variable_of_each_shaping_entry_is_matched_and_every_other_name_passes() {
    let matched = [
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTDOCFLAGS",
        "CARGO_ENCODED_RUSTDOCFLAGS",
        "CARGO_RESOLVER",
        "CARGO_RESOLVER_LOCKFILE_PATH",
        "RUSTC_BOOTSTRAP",
        "CARGO_BUILD_RUSTC",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_TARGET",
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_BUILD_BUILD_DIR",
        "CARGO_BUILD_DEP_INFO_BASEDIR",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_BUILD_RUSTDOCFLAGS",
        "CARGO_PROFILE_DEV_OPT_LEVEL",
        "CARGO_PROFILE_RELEASE_LTO",
        "CARGO_TARGET_DIR",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER",
        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER",
        "CARGO_UNSTABLE_BUILD_STD",
        "CARGO_PATCH_CRATES_IO",
        "CARGO_SOURCE_CRATES_IO_REPLACE_WITH",
        "CARGO_PATHS",
        "CARGO_ENV_CC",
        "CARGO_PROFILE",
        "CARGO_HOST",
        "CARGO_HOST_LINKER",
        "CARGO_HOST_RUSTFLAGS",
        "CARGO_HOST_AARCH64_UNKNOWN_LINUX_GNU_RUNNER",
        "CARGO_TARGET_APPLIES_TO_HOST",
    ];
    for name in matched {
        assert!(shapes_as_variable(name), "{name}");
    }
    let passed = [
        "CARGO",
        "CARGO_HOME",
        "CARGO_BUILD_JOBS",
        "CARGO_BUILD_RUSTC_",
        "CARGO_BUILD_TARGETS",
        "CARGO_INCREMENTAL",
        "CARGO_TERM_COLOR",
        "CARGO_MANIFEST_DIR",
        "CARGO_PKG_NAME",
        "CARGO_PROFILES",
        "CARGO_TARGETED",
        "CARGO_ENV",
        "CARGO_PATHSX",
        "CARGO_HOSTNAME",
        "CARGO_HOSTS",
        "HOST",
        "CARGO_REGISTRY_TOKEN",
        "RUSTUP_TOOLCHAIN",
        "RUST_TEST_THREADS",
        "RUSTFLAGS_",
        "rustflags",
        "PATH",
        "",
    ];
    for name in passed {
        assert!(!shapes_as_variable(name), "{name}");
    }
}
