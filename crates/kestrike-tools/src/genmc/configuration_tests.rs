use super::{ADMITTED_TARGET, NotTable, projected, shapes_as_variable, shaping};
use crate::json::{Object, Value, parse, text_sorted};

const LSE: &str = r#"{"cfg(target_arch = \"aarch64\")":{"rustdocflags":["-C","target-feature=+lse"],"rustflags":["-C","target-feature=+lse"]}}"#;

/// The projection test uses `s3cr3t` in credentials and `hidden` in key names to detect leaks.
const HOLDING_SECRETS: &str = r#"{
  "registry": {"token": "s3cr3t-registry-token", "hidden-default": "internal"},
  "registries": {"hidden-internal": {"token": "s3cr3t-internal", "index": "https://user:s3cr3t@registry.example/index"}},
  "http": {"proxy": "http://alice:s3cr3t@proxy.example:3128"},
  "net": {"hidden-retry": 3},
  "alias": {"kani": ["kani", "--token", "s3cr3t-alias"], "hidden-b": "build --token s3cr3t"},
  "build": {"jobs": 3, "rustc-wrapper": "/opt/s3cr3t/wrapper", "rustflags": ["--cfg", "s3cr3t"], "hidden-key": 1},
  "env": {"CARGO_REGISTRY_TOKEN": "s3cr3t-env", "OTHER": {"value": "s3cr3t-other", "force": true}},
  "source": {"hidden-mirror": {"registry": "https://user:s3cr3t@mirror.example/index"}},
  "patch": {"https://user:s3cr3t@git.example/repo": {"hidden-crate": {"path": "/s3cr3t"}}},
  "paths": ["/home/s3cr3t/override"],
  "profile": {"dev": {"hidden-level": 3}},
  "unstable": {"hidden-flag": true},
  "resolver": {"lockfile-path": "/s3cr3t/hidden.lock"},
  "target": {"hidden-triple": {"linker": "/opt/s3cr3t/ld", "runner": "run --key s3cr3t"}}
}"#;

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
    let projection = written(&object(HOLDING_SECRETS));
    assert_eq!(
        projection,
        concat!(
            r#"{"alias":{"kani":null},"build":{"rustc-wrapper":null,"rustflags":null},"#,
            r#""env":{"CARGO_REGISTRY_TOKEN":null,"OTHER":null},"patch":null,"paths":null,"#,
            r#""profile":null,"resolver":null,"source":null,"target":null,"unstable":null}"#
        )
    );
    for planted in ["s3cr3t", "hidden", "alice", "proxy.example", "3128"] {
        assert!(
            !projection.contains(planted),
            "{planted} reached {projection}"
        );
    }
}

#[test]
fn shaping_names_the_same_entries_for_a_configuration_and_its_projection() {
    let lse = format!(r#"{{"target":{LSE},"build":{{"jobs":2}},"env":{{"OTHER":"x"}}}}"#);
    let rows: [(&str, &[&str]); 9] = [
        ("{}", &[]),
        (&lse, &[]),
        (
            HOLDING_SECRETS,
            &[
                "profile",
                "target",
                "unstable",
                "patch",
                "source",
                "paths",
                "resolver",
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
            r#"{"build":{"target-dir":"x","rustc":"r","build-dir":"b","target":"t"}}"#,
            &[
                "build.rustc",
                "build.target",
                "build.target-dir",
                "build.build-dir",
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
    let linker = reordered.replace(r#""rustflags""#, r#""linker":"/opt/s3cr3t/ld","rustflags""#);
    assert_eq!(written(&object(&linker)), r#"{"target":null}"#);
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
