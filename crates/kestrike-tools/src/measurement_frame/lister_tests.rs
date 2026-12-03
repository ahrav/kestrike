use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;
use crate::environ::{Environ, get, set};
use crate::fixtures::tests::script;
use crate::hit_gate::Kind;
use crate::measurement_frame::tracked_tree::{
    StandIns, environ, refused, sources, stand_ins, starts,
};
use crate::paths::tests::Scratch;

fn rows(listed: &[Declaration]) -> Vec<(String, String, String)> {
    listed
        .iter()
        .map(|row| {
            (
                row.build().to_string(),
                row.kind().to_string(),
                row.text().to_string(),
            )
        })
        .collect()
}

fn item(text: &str) -> Vec<(String, String, String)> {
    vec![("production".to_owned(), "item".to_owned(), text.to_owned())]
}

fn command(cargo: &Path) -> String {
    format!(
        "{} build --quiet --release --message-format=json-render-diagnostics --package source-anchors \
         --target host-tuple",
        cargo.display()
    )
}

fn with(scratch: &Scratch, cargo: &Path) -> Sources {
    sources(&scratch.0).with_cargo(cargo.as_os_str().to_owned())
}

#[test]
fn the_lister_is_built_once_per_process_and_runs_once_per_distinct_source() {
    let scratch = Scratch::new("lister-once");
    let StandIns { cargo, log, .. } = stand_ins(&scratch.0);
    let sources_listed = [
        "pub fn one() {}\n",
        "pub struct Two;\n",
        "pub enum Three { A }\n",
    ];
    let calls = [
        sources_listed[0],
        sources_listed[1],
        sources_listed[2],
        sources_listed[0],
    ];
    let mut reader = with(&scratch, &cargo);
    let listed: Vec<_> = calls
        .iter()
        .map(|source| rows(&rust_declarations(&mut reader, source).expect("listed")))
        .collect();
    assert_eq!(listed[0], item("pub fn one"));
    assert_eq!(listed[1], item("pub struct Two"));
    assert_eq!(listed[2], item("pub enum Three"));
    assert_eq!(listed[3], listed[0]);
    assert_eq!(starts(&log), ["cargo", "lister", "lister", "lister"]);

    fs::remove_file(&log).expect("the log is emptied");
    for source in calls {
        rust_declarations(&mut with(&scratch, &cargo), source).expect("listed");
    }
    assert_eq!(
        starts(&log),
        [
            "cargo", "lister", "cargo", "lister", "cargo", "lister", "cargo", "lister"
        ]
    );
}

fn recording(directory: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let StandIns {
        lister,
        lister_environ,
        ..
    } = stand_ins(directory);
    let cargo = directory.join("recording-cargo");
    let args = directory.join("args");
    let environ = directory.join("environ");
    script(
        &cargo,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n/usr/bin/cat /proc/$$/environ > '{}'\necho \
             '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"source-anchors\"}},\"executable\":\"{}\"}}'\n",
            args.display(),
            environ.display(),
            lister.display()
        ),
    );
    (cargo, args, environ, lister_environ)
}

fn recorded_environ(path: &Path) -> Environ {
    let bytes = fs::read(path).expect("the environment is recorded");
    bytes
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let at = entry
                .iter()
                .position(|&byte| byte == b'=')
                .expect("an entry holds `=`");
            (
                OsStr::from_bytes(&entry[..at]).to_owned(),
                OsStr::from_bytes(&entry[at + 1..]).to_owned(),
            )
        })
        .collect()
}

fn whole(mut environ: Environ) -> Environ {
    environ.sort();
    environ
}

fn sorted(mut environ: Environ) -> Environ {
    environ.retain(|(name, _)| name != "CARGO_ENCODED_RUSTFLAGS");
    environ.sort();
    environ
}

#[test]
fn the_lister_is_a_host_executable_whatever_target_the_environment_names() {
    let scratch = Scratch::new("lister-target");
    let (cargo, args, recorded, listed_in) = recording(&scratch.0);
    let mut caller = environ();
    let foreign = if std::env::consts::ARCH == "x86_64" {
        "aarch64-unknown-linux-gnu"
    } else {
        "x86_64-unknown-linux-gnu"
    };
    set(&mut caller, "CARGO_BUILD_TARGET", foreign.into());
    let mut reader =
        Sources::new(scratch.0.clone(), scratch.0.clone(), caller.clone()).with_cargo(cargo.into());
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
    let given = fs::read_to_string(&args).expect("the arguments are recorded");
    assert_eq!(
        given,
        "build\n--quiet\n--release\n--message-format=json-render-diagnostics\n--package\nsource-anchors\n--target\nhost-tuple\n"
    );
    let started = recorded_environ(&recorded);
    assert_eq!(
        get(&started, "CARGO_ENCODED_RUSTFLAGS"),
        Some(&OsString::new())
    );
    assert_eq!(sorted(started), sorted(caller.clone()));
    assert_eq!(whole(recorded_environ(&listed_in)), whole(caller.clone()));
    assert_eq!(reader.environ(), &caller);
}

#[test]
fn the_lister_runs_by_itself_whatever_rustflags_the_environment_names() {
    let triple = format!(
        "CARGO_TARGET_{}_UNKNOWN_LINUX_GNU_RUSTFLAGS",
        std::env::consts::ARCH.to_uppercase()
    );
    for (name, value) in [
        ("RUSTFLAGS", "-C prefer-dynamic"),
        ("CARGO_ENCODED_RUSTFLAGS", "-C\x1fprefer-dynamic"),
        ("CARGO_BUILD_RUSTFLAGS", "-C prefer-dynamic"),
        (triple.as_str(), "-C prefer-dynamic"),
    ] {
        let scratch = Scratch::new("lister-flags");
        let (cargo, _, recorded, listed_in) = recording(&scratch.0);
        let mut caller = environ();
        set(&mut caller, name, value.into());
        let mut reader = Sources::new(scratch.0.clone(), scratch.0.clone(), caller.clone())
            .with_cargo(cargo.into());
        let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
        assert_eq!(listed, item("pub fn one"), "{name}");
        let started = recorded_environ(&recorded);
        assert_eq!(
            get(&started, "CARGO_ENCODED_RUSTFLAGS"),
            Some(&OsString::new()),
            "{name}"
        );
        assert_eq!(sorted(started), sorted(caller.clone()), "{name}");
        assert_eq!(
            whole(recorded_environ(&listed_in)),
            whole(caller.clone()),
            "{name}"
        );
        assert_eq!(
            get(reader.environ(), name),
            Some(&OsString::from(value)),
            "{name}"
        );
    }
}

#[test]
fn a_rust_source_is_refused_when_the_lister_does_not_run() {
    let scratch = Scratch::new("lister-unrun");
    let StandIns { cargo, log, .. } = stand_ins(&scratch.0);
    let absent = scratch.0.join("absent-cargo");
    let mut reader = with(&scratch, &absent);
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
        (
            Kind::Refused,
            format!(
                "`{}` did not run: No such file or directory (os error 2)",
                command(&absent)
            )
        )
    );
    script(
        &absent,
        &fs::read_to_string(&cargo).expect("the stand-in is read"),
    );
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
    assert_eq!(starts(&log), ["cargo", "lister"]);
}

#[test]
fn a_failed_start_of_the_lister_keeps_no_rows_and_the_next_call_on_the_value_lists() {
    let scratch = Scratch::new("lister-later");
    let StandIns {
        cargo, lister, log, ..
    } = stand_ins(&scratch.0);
    let kept = scratch.0.join("lister-kept");
    fs::rename(&lister, &kept).expect("the lister is moved aside");
    let mut reader = with(&scratch, &cargo);
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
        (
            Kind::Refused,
            format!(
                "`{}` did not run: No such file or directory (os error 2)",
                lister.display()
            )
        )
    );
    fs::rename(&kept, &lister).expect("the lister is put back");
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
    assert_eq!(starts(&log), ["cargo", "lister"]);
}

fn cargo_printing(directory: &Path, body: &str) -> PathBuf {
    let cargo = directory.join("printing-cargo");
    script(&cargo, &format!("#!/bin/sh\n{body}\n"));
    cargo
}

fn artifact(executable: &str) -> String {
    format!(
        r#"{{"reason":"compiler-artifact","target":{{"name":"source-anchors"}},"executable":"{executable}"}}"#
    )
}

#[test]
fn a_build_that_names_no_executable_or_two_is_refused_beside_one_that_names_one() {
    let scratch = Scratch::new("lister-count");
    let StandIns { lister, .. } = stand_ins(&scratch.0);
    let shown = lister.display().to_string();
    let passed_over = [
        "not json".to_owned(),
        "[1]".to_owned(),
        r#"{"reason":"build-finished","success":true}"#.to_owned(),
        format!(
            r#"{{"reason":"compiler-artifact","target":{{"name":"other"}},"executable":"{shown}"}}"#
        ),
        r#"{"reason":"compiler-artifact","target":{"name":"source-anchors"},"executable":""}"#
            .to_owned(),
        r#"{"reason":"compiler-artifact","executable":"/x"}"#.to_owned(),
        format!(
            r#"{{"reason":"compiler-message","target":{{"name":"source-anchors"}},"executable":"{shown}"}}"#
        ),
        r#"{"reason":"build-script-executed","target":[]}"#.to_owned(),
    ];
    for (lines, count) in [
        (passed_over.to_vec(), 0),
        ([artifact(&shown), artifact(&shown)].to_vec(), 2),
    ] {
        let body: String = lines
            .iter()
            .map(|line| format!("echo '{line}'\n"))
            .collect();
        let cargo = cargo_printing(&scratch.0, &body);
        assert_eq!(
            refused(rust_declarations(
                &mut with(&scratch, &cargo),
                "pub fn one() {}\n"
            )),
            (
                Kind::Refused,
                format!(
                    "`{}` named {count} source-anchors executables, not one",
                    command(&cargo)
                )
            )
        );
    }
    let mut one: Vec<String> = passed_over.to_vec();
    one.push(artifact(&shown));
    let body: String = one.iter().map(|line| format!("echo '{line}'\n")).collect();
    let cargo = cargo_printing(&scratch.0, &body);
    let listed =
        rows(&rust_declarations(&mut with(&scratch, &cargo), "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
}

#[test]
fn an_artifact_line_whose_target_is_no_object_is_a_fault() {
    let scratch = Scratch::new("lister-target-shape");
    for target in ["[]", "null", "\"source-anchors\""] {
        let cargo = cargo_printing(
            &scratch.0,
            &format!(
                r#"echo '{{"reason":"compiler-artifact","target":{target},"executable":"/x"}}'"#
            ),
        );
        let (kind, sentence) = refused(rust_declarations(
            &mut with(&scratch, &cargo),
            "pub fn one() {}\n",
        ));
        assert_eq!(kind, Kind::Fault, "{target}");
        assert_eq!(
            sentence,
            format!(
                "`{}` printed a compiler-artifact line whose target is no object",
                command(&cargo)
            )
        );
    }
}

#[test]
fn a_failed_build_is_refused_with_the_last_line_of_its_standard_error_or_a_default() {
    let scratch = Scratch::new("lister-failed");
    for (body, sentence) in [
        (
            "echo 'error: one' >&2; echo '  error: two  ' >&2; echo ' ' >&2; exit 101",
            "  error: two",
        ),
        ("echo out; exit 1", "source-anchors failed"),
        ("printf 'bad \\377 byte' >&2; exit 1", "bad \u{fffd} byte"),
    ] {
        let cargo = cargo_printing(&scratch.0, body);
        assert_eq!(
            refused(rust_declarations(
                &mut with(&scratch, &cargo),
                "pub fn one() {}\n"
            )),
            (Kind::Refused, sentence.to_owned()),
            "{body}"
        );
    }
}

#[test]
fn a_build_past_its_limit_did_not_run() {
    let scratch = Scratch::new("lister-slow");
    let cargo = cargo_printing(&scratch.0, "exec /usr/bin/sleep 30");
    let mut reader = with(&scratch, &cargo).with_limit(Duration::from_millis(300));
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
        (
            Kind::Refused,
            format!(
                "`{}` did not run: timed out after 0.3 seconds",
                command(&cargo)
            )
        )
    );
}

fn lister_printing(scratch: &Scratch, body: &str) -> Sources {
    let lister = scratch.0.join("printing-lister");
    script(
        &lister,
        &format!("#!/bin/sh\n/usr/bin/cat > /dev/null\n{body}\n"),
    );
    let cargo = cargo_printing(
        &scratch.0,
        &format!("echo '{}'", artifact(&lister.display().to_string())),
    );
    with(scratch, &cargo)
}

#[test]
fn a_row_whose_build_is_neither_production_nor_gated_is_a_fault() {
    let scratch = Scratch::new("lister-build");
    let lister = scratch.0.join("printing-lister");
    for build in ["staged", "", "Production", "gated "] {
        let body =
            format!("printf 'production\\titem\\tpub fn one\\n{build}\\titem\\tpub fn two\\n'");
        let mut reader = lister_printing(&scratch, &body);
        assert_eq!(
            refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
            (
                Kind::Fault,
                format!(
                    "`{}` listed a row whose build is neither production nor gated: '{build}\\titem\\tpub fn two'",
                    lister.display()
                )
            ),
            "{build:?}"
        );
    }
    let mut reader = lister_printing(
        &scratch,
        "printf 'production\\titem\\tpub fn one\\ngated\\titem\\tpub fn two\\n'",
    );
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    let builds: Vec<&str> = listed.iter().map(|(build, _, _)| build.as_str()).collect();
    assert_eq!(builds, ["production", "gated"]);
}

#[test]
fn a_listing_of_a_row_without_three_fields_or_of_bytes_that_are_no_utf8_is_a_fault() {
    let scratch = Scratch::new("lister-rows");
    let lister = scratch.0.join("printing-lister");
    for (body, sentence) in [
        (
            "printf 'production\\titem\\n'",
            "listed a row of 2 fields: 'production\\titem'",
        ),
        (
            "printf 'production\\titem\\tpub fn one\\textra\\n'",
            "listed a row of 4 fields: 'production\\titem\\tpub fn one\\textra'",
        ),
        (
            "printf 'production\\titem\\tpub fn \\377\\n'",
            "listed output that is not UTF-8: invalid utf-8 sequence of 1 bytes from index 23",
        ),
    ] {
        let mut reader = lister_printing(&scratch, body);
        assert_eq!(
            refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
            (Kind::Fault, format!("`{}` {sentence}", lister.display())),
            "{body}"
        );
    }
    let mut reader = lister_printing(
        &scratch,
        "printf 'production\\titem\\tpub fn one\\ngated\\tfield\\tpub held\\n'",
    );
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    assert_eq!(
        listed,
        [
            (
                "production".to_owned(),
                "item".to_owned(),
                "pub fn one".to_owned()
            ),
            (
                "gated".to_owned(),
                "field".to_owned(),
                "pub held".to_owned()
            ),
        ]
    );
}

#[test]
fn a_lister_that_fails_or_passes_its_limit_is_refused() {
    let scratch = Scratch::new("lister-fails");
    let lister = scratch.0.join("printing-lister");
    let mut reader = lister_printing(&scratch, "echo 'error: does not parse' >&2; exit 2");
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn one(\n")),
        (Kind::Refused, "error: does not parse".to_owned())
    );
    let mut slow =
        lister_printing(&scratch, "exec /usr/bin/sleep 30").with_limit(Duration::from_millis(300));
    slow.listed().lister = Some(lister.clone());
    assert_eq!(
        refused(rust_declarations(&mut slow, "pub fn one() {}\n")),
        (
            Kind::Refused,
            format!(
                "`{}` did not run: timed out after 0.3 seconds",
                lister.display()
            )
        )
    );
}

#[test]
fn an_executable_that_is_no_text_does_not_count_and_one_that_cannot_be_a_path_is_a_fault() {
    let scratch = Scratch::new("lister-executable");
    let StandIns { lister, .. } = stand_ins(&scratch.0);
    let numbered =
        r#"{"reason":"compiler-artifact","target":{"name":"source-anchors"},"executable":7}"#;
    let cargo = cargo_printing(
        &scratch.0,
        &format!(
            "echo '{numbered}'\necho '{}'",
            artifact(&lister.display().to_string())
        ),
    );
    let listed =
        rows(&rust_declarations(&mut with(&scratch, &cargo), "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
    let cargo = cargo_printing(&scratch.0, &format!("echo '{numbered}'"));
    assert_eq!(
        refused(rust_declarations(
            &mut with(&scratch, &cargo),
            "pub fn one() {}\n"
        )),
        (
            Kind::Refused,
            format!(
                "`{}` named 0 source-anchors executables, not one",
                command(&cargo)
            )
        )
    );
    let cargo = cargo_printing(&scratch.0, &format!("echo '{}'", artifact("/x\\ud800")));
    assert_eq!(
        refused(rust_declarations(
            &mut with(&scratch, &cargo),
            "pub fn one() {}\n"
        )),
        (
            Kind::Fault,
            format!(
                "`{}` named the executable '/x\\ud800', which cannot be encoded as a path",
                command(&cargo)
            )
        )
    );
}

#[test]
fn the_listing_is_cut_at_every_line_break_a_text_holds() {
    let scratch = Scratch::new("lister-breaks");
    let lister = scratch.0.join("printing-lister");
    let mut reader = lister_printing(&scratch, "printf 'production\\titem\\tpub fn a\\034b\\n'");
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn a() {}\n")),
        (
            Kind::Fault,
            format!("`{}` listed a row of 1 fields: 'b'", lister.display())
        )
    );
    let mut reader = lister_printing(&scratch, "printf 'production\\titem\\tpub fn a\\r\\n'");
    let listed = rows(&rust_declarations(&mut reader, "pub fn a() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn a"));
}

#[test]
fn the_build_and_the_lister_run_in_the_build_directory_and_git_reads_the_root() {
    let root = crate::measurement_frame::tracked_tree::repository(
        "lister-root",
        &[("rooted.rs", b"root\n")],
    );
    crate::measurement_frame::tracked_tree::commit(&root.0, "Hold one file at the root");
    let build = Scratch::new("lister-build");
    let StandIns {
        cargo, places, log, ..
    } = stand_ins(&build.0);
    let mut reader =
        Sources::new(root.0.clone(), build.0.clone(), environ()).with_cargo(cargo.into());
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
    assert_eq!(starts(&log), ["cargo", "lister"]);
    let shown = build.0.display().to_string();
    assert_eq!(starts(&places), [shown.as_str(), shown.as_str()]);
    let tracked = crate::measurement_frame::tracked(&mut reader).expect("the root is listed");
    assert_eq!(
        tracked.get(&Text::from("")),
        Some(&std::collections::BTreeSet::from([Text::from("rooted.rs")]))
    );
    assert_eq!(
        crate::measurement_frame::git_show(&reader, &Text::from("HEAD"), &Text::from("rooted.rs")),
        Ok(Some(b"root\n".to_vec()))
    );
}

#[test]
fn the_build_output_is_cut_at_every_line_break_a_text_holds() {
    let scratch = Scratch::new("lister-build-breaks");
    let StandIns { lister, .. } = stand_ins(&scratch.0);
    let split = "{\"reason\":\"compiler-artifact\",\"target\":{\"name\":\"source-anchors\"},\"executable\":\"/x\u{2028}y\"}";
    let cargo = cargo_printing(&scratch.0, &format!("echo '{split}'"));
    assert_eq!(
        refused(rust_declarations(
            &mut with(&scratch, &cargo),
            "pub fn one() {}\n"
        )),
        (
            Kind::Refused,
            format!(
                "`{}` named 0 source-anchors executables, not one",
                command(&cargo)
            )
        )
    );
    let cargo = cargo_printing(
        &scratch.0,
        &format!(
            "echo '{split}'\necho '{}'",
            artifact(&lister.display().to_string())
        ),
    );
    let listed =
        rows(&rust_declarations(&mut with(&scratch, &cargo), "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
}

fn first_then(directory: &Path, name: &str, first: &str, then: &str) -> PathBuf {
    let program = directory.join(name);
    let flag = directory.join(format!("{name}.ran"));
    script(
        &program,
        &format!(
            "#!/bin/sh\necho {name} >> '{}'\nif [ ! -e '{}' ]; then\n: > '{}'\n{first}\nfi\n{then}\n",
            directory.join("starts.log").display(),
            flag.display(),
            flag.display()
        ),
    );
    program
}

#[test]
fn an_executable_path_holding_a_nul_is_a_fault_and_the_next_call_builds_again() {
    let scratch = Scratch::new("lister-nul");
    let StandIns { lister, log, .. } = stand_ins(&scratch.0);
    let cargo = first_then(
        &scratch.0,
        "cargo",
        &format!("echo '{}'; exit 0", artifact("/x\\u0000y")),
        &format!("echo '{}'", artifact(&lister.display().to_string())),
    );
    let mut reader = with(&scratch, &cargo);
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
        (
            Kind::Fault,
            format!(
                "`{}` named the executable '/x\\x00y', which cannot be encoded as a path",
                command(&cargo)
            )
        )
    );
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
    assert_eq!(starts(&log), ["cargo", "cargo", "lister"]);
}

#[test]
fn a_build_that_prints_an_artifact_and_fails_keeps_nothing_and_the_next_call_builds_again() {
    let scratch = Scratch::new("lister-build-retry");
    let StandIns { lister, log, .. } = stand_ins(&scratch.0);
    let stale = scratch.0.join("stale-lister");
    let cargo = first_then(
        &scratch.0,
        "cargo",
        &format!(
            "echo '{}'; echo failed >&2; exit 1",
            artifact(&stale.display().to_string())
        ),
        &format!("echo '{}'", artifact(&lister.display().to_string())),
    );
    let mut reader = with(&scratch, &cargo);
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
        (Kind::Refused, "failed".to_owned())
    );
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn one"));
    assert_eq!(starts(&log), ["cargo", "cargo", "lister"]);
}

#[test]
fn a_lister_that_prints_rows_and_fails_keeps_none_and_the_next_call_lists_again() {
    let scratch = Scratch::new("lister-rows-retry");
    let StandIns {
        cargo, lister, log, ..
    } = stand_ins(&scratch.0);
    let replaced = first_then(
        &scratch.0,
        "lister",
        "/usr/bin/cat > /dev/null; printf 'production\\titem\\tpub fn stale\\n'; echo failed >&2; exit 1",
        "/usr/bin/cat > /dev/null; printf 'production\\titem\\tpub fn fresh\\n'",
    );
    assert_eq!(
        replaced, lister,
        "the stand-in Cargo names the program this case wrote"
    );
    let mut reader = with(&scratch, &cargo);
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
        (Kind::Refused, "failed".to_owned())
    );
    let listed = rows(&rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed"));
    assert_eq!(listed, item("pub fn fresh"));
    assert_eq!(starts(&log), ["cargo", "lister", "lister"]);
}

#[test]
fn a_setting_replaced_on_a_warmed_value_drops_the_lister_and_its_rows() {
    let scratch = Scratch::new("lister-reset");
    let StandIns { cargo, log, .. } = stand_ins(&scratch.0);
    let mut reader = with(&scratch, &cargo);
    rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed");
    rust_declarations(&mut reader, "pub fn one() {}\n").expect("kept");
    assert_eq!(starts(&log), ["cargo", "lister"]);
    let mut reader = reader.with_limit(Duration::from_secs(600));
    rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed again");
    assert_eq!(starts(&log), ["cargo", "lister", "cargo", "lister"]);
}

#[test]
fn a_variable_name_holding_an_equals_sign_starts_no_build_beside_a_value_that_holds_one() {
    let scratch = Scratch::new("lister-names");
    let StandIns { cargo, log, .. } = stand_ins(&scratch.0);
    let mut named = environ();
    named.push(("CASE=NAME".into(), "1".into()));
    let mut reader =
        Sources::new(scratch.0.clone(), scratch.0.clone(), named).with_cargo(cargo.clone().into());
    assert_eq!(
        refused(rust_declarations(&mut reader, "pub fn one() {}\n")),
        (
            Kind::Refused,
            format!(
                "`{}` did not run: illegal environment variable name",
                command(&cargo)
            )
        )
    );
    assert!(starts(&log).is_empty(), "no child starts");
    let mut valued = environ();
    valued.push(("CASE".into(), "NAME=1".into()));
    let mut reader =
        Sources::new(scratch.0.clone(), scratch.0.clone(), valued).with_cargo(cargo.into());
    rust_declarations(&mut reader, "pub fn one() {}\n").expect("listed");
    assert_eq!(starts(&log), ["cargo", "lister"]);
}
