use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

use super::{Roots, Site, check_command, check_config, relative_to};
use crate::genmc::case::tests::{declaration, packaged, root};
use crate::genmc::refusal::Error;
use crate::json::{Object, Text, Value, parse};
use crate::paths::tests::Scratch;

const LSE_CONFIG: &str = "{\"target\":{\"cfg(target_arch = \\\"aarch64\\\")\":{\"rustdocflags\":[\"-C\",\
\"target-feature=+lse\"],\"rustflags\":[\"-C\",\"target-feature=+lse\"]}}}\n";

fn configured(bytes: Option<&[u8]>) -> Result<(), String> {
    let scratch = Scratch::new("check-config");
    if let Some(bytes) = bytes {
        fs::write(scratch.0.join("cargo-config.json"), bytes).expect("the configuration writes");
    }
    check_config(&scratch.0).map_err(|error| match error {
        Error::Refusal(refusal) => refusal.reason().to_owned(),
        other => panic!("a refusal, not {other:?}"),
    })
}

fn refused(text: &str) -> String {
    configured(Some(text.as_bytes())).expect_err("the configuration is refused")
}

#[test]
fn a_recorded_configuration_admits_the_lse_table_alone() {
    assert_eq!(configured(Some(LSE_CONFIG.as_bytes())), Ok(()));
    let reordered = r#"{"target": {"cfg(target_arch = \"aarch64\")": {"rustflags": ["-C", "target-feature=+lse"], "rustdocflags": ["-C", "target-feature=+lse"]}}, "build": {"jobs": 2}}"#;
    assert_eq!(configured(Some(reordered.as_bytes())), Ok(()));
    #[rustfmt::skip]
    let rows = [
        (r#"{"profile": {}, "source": {}}"#, "the cargo configuration sets profile, source"),
        (r#"{"target": {"x": {}}}"#, "the cargo configuration sets target"),
        (r#"{"build": {"jobs": 4, "target-dir": "x", "rustc": "r"}}"#, "the cargo configuration sets build.rustc, build.target-dir"),
        (r#"{"env": {"RUSTFLAGS": "x", "OTHER": "y", "CARGO_HOME": "z", "CASE": "c"}}"#,
         "the cargo configuration sets env.CARGO_HOME, env.CASE, env.RUSTFLAGS"),
        ("[1]", "the recorded cargo configuration is not a table"),
        (r#"{"build": [1]}"#, "malformed evidence: the recorded cargo configuration's build is not a table"),
        (r#"{"env": "x"}"#, "malformed evidence: the recorded cargo configuration's env is not a table"),
    ];
    for (text, reason) in rows {
        assert_eq!(refused(text), reason, "{text}");
    }
    let linker = LSE_CONFIG.replace(
        "\"rustdocflags\"",
        "\"linker\":\"/usr/bin/ld\",\"rustdocflags\"",
    );
    assert_eq!(refused(&linker), "the cargo configuration sets target");
}

#[test]
fn a_configuration_that_is_missing_or_unreadable_is_a_tool_failure() {
    assert_eq!(
        configured(None),
        Err("the lane left no recorded cargo configuration".to_owned())
    );
    let unreadable = "the recorded cargo configuration is unreadable: ";
    assert!(refused("{").starts_with(unreadable));
    let bytes = configured(Some(b"\xff")).expect_err("the configuration is refused");
    assert!(bytes.starts_with(unreadable), "{bytes}");
    let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
    assert!(refused(&deep).starts_with("malformed evidence: "));
}

struct Command {
    argv: Vec<String>,
    env: Object,
}

fn command(evidence: &Path) -> Command {
    let manifest = root().join("verification/genmc/packages/run-join-production/Cargo.toml");
    let argv = vec![
        "/genmc/build/bin/genmc".to_owned(),
        "-rc11".to_owned(),
        "--disable-estimation".to_owned(),
        format!(
            "--dump-error-graph={}",
            evidence.join("genmc-join-production.dot").display()
        ),
        manifest.display().to_string(),
    ];
    let mut env = Object::new();
    for (name, value) in [
        ("CASE", "join-production"),
        ("RUSTUP_TOOLCHAIN", "nightly-2026-07-27"),
        ("RUSTC", "/toolchain/bin/rustc"),
        ("RUSTC_WRAPPER", ""),
        ("RUSTC_WORKSPACE_WRAPPER", ""),
    ] {
        env.insert(name, Value::String(value.into()));
    }
    Command { argv, env }
}

/// The parts of `path` as Python's `PurePosixPath.parts` gives them: the root `/`, then each component.
fn parts_of(path: &Path) -> Vec<String> {
    path.components()
        .map(|part| match part {
            Component::RootDir => "/".to_owned(),
            other => other.as_os_str().to_string_lossy().into_owned(),
        })
        .collect()
}

/// The roots of the lane's own command for `evidence`: the evidence directory and the checkout root.
fn lane_roots(evidence: &Path) -> Roots {
    Roots {
        graph: evidence.display().to_string(),
        checkout: parts_of(&root()),
    }
}

/// The checkout root as the value error writes it.
fn quoted_root() -> String {
    Text::from_os(root().as_os_str()).repr()
}

/// The value error a package `manifest` outside the checkout gives, with the checkout root.
fn outside(manifest: &str) -> String {
    format!(
        "{} is not in the subpath of {} OR one path is relative and the other is absolute.",
        Text::from(manifest).repr(),
        quoted_root()
    )
}

/// An item of a recorded command as a refusal lists it, with the evidence directory written `<EV>`.
fn listed_item(item: &str, evidence: &Path) -> String {
    Text::from(item)
        .repr()
        .replace(&evidence.display().to_string(), "<EV>")
}

fn commanded(evidence: &Path, command: &Command) -> Result<Roots, String> {
    let record = parse(
        r#"{"binary": {"path": "/genmc/build/bin/genmc"}, "rustc": {"name": "nightly-2026-07-27", "toolchain": "/toolchain"}}"#,
    )
    .expect("JSON");
    check_command(
        &root(),
        "join-production",
        &declaration(),
        &record,
        &command.argv,
        &command.env,
        evidence,
        Site::Lane,
    )
    .map_err(|error| match error {
        Error::Refusal(refusal) => refusal
            .reason()
            .replace(&evidence.display().to_string(), "<EV>"),
        other => panic!("a refusal, not {other:?}"),
    })
}

#[test]
fn a_command_is_the_identified_genmc_with_the_cases_own_graph_and_manifest() {
    let scratch = Scratch::new("check-command");
    let evidence = &scratch.0;
    let good = command(evidence);
    assert_eq!(commanded(evidence, &good), Ok(lane_roots(evidence)));
    let manifest = root().join("verification/genmc/packages/run-join-production/Cargo.toml");
    let wanted = format!(
        "not genmc -rc11 --disable-estimation --dump-error-graph=<EV>/genmc-join-production.dot {}",
        manifest.display()
    );
    let other = root().join("verification/genmc/packages/run-other/Cargo.toml");
    let changes: [(usize, String); 5] = [
        (0, "/other/genmc".to_owned()),
        (2, "--estimation".to_owned()),
        (3, "--dump-error-graph=/elsewhere.dot".to_owned()),
        (4, other.display().to_string()),
        (
            4,
            "/srv/other/verification/genmc/packages/run-join-production/Cargo.toml".to_owned(),
        ),
    ];
    for (at, argument) in changes {
        let mut changed = command(evidence);
        changed.argv[at] = argument;
        let shown: Vec<String> = changed
            .argv
            .iter()
            .map(|item| listed_item(item, evidence))
            .collect();
        assert_eq!(
            commanded(evidence, &changed),
            Err(format!(
                "join-production ran [{}], {wanted}",
                shown.join(", ")
            )),
            "{at}"
        );
    }
    let mut wrapped = command(evidence);
    wrapped
        .env
        .insert("RUSTC_WRAPPER", Value::String("sccache".into()));
    assert_eq!(
        commanded(evidence, &wrapped),
        Err(
            "join-production ran with {'CASE': 'join-production', 'RUSTUP_TOOLCHAIN': \
'nightly-2026-07-27', 'RUSTC': '/toolchain/bin/rustc', 'RUSTC_WRAPPER': 'sccache', \
'RUSTC_WORKSPACE_WRAPPER': ''}, not {'CASE': 'join-production', 'RUSTUP_TOOLCHAIN': \
'nightly-2026-07-27', 'RUSTC': '/toolchain/bin/rustc', 'RUSTC_WRAPPER': '', \
'RUSTC_WORKSPACE_WRAPPER': ''}"
                .to_owned()
        )
    );
    let mut extra = command(evidence);
    extra.env.insert("EXTRA", Value::String("1".into()));
    assert!(commanded(evidence, &extra).is_err());
    let mut reordered = command(evidence);
    let mut entries: Vec<_> = reordered.env.iter().cloned().collect();
    entries.reverse();
    reordered.env = Object::new();
    for (name, value) in entries {
        reordered.env.insert(name, value);
    }
    assert_eq!(commanded(evidence, &reordered), Ok(lane_roots(evidence)));
    let short = Command {
        argv: vec!["x".to_owned()],
        env: good.env.clone(),
    };
    assert_eq!(
        commanded(evidence, &short),
        Err(format!("join-production ran ['x'], {wanted}"))
    );
}

#[test]
fn every_shaping_table_and_build_key_is_named_in_order() {
    let all = r#"{"source": {}, "patch": {}, "unstable": {}, "target": {}, "profile": {}, "build": {"rustdocflags": 1, "rustflags": 1, "dep-info-basedir": 1, "build-dir": 1, "target-dir": 1, "target": 1, "rustc-workspace-wrapper": 1, "rustc-wrapper": 1, "rustc": 1, "jobs": 1}}"#;
    assert_eq!(
        refused(all),
        "the cargo configuration sets profile, target, unstable, patch, source, build.rustc, \
         build.rustc-wrapper, build.rustc-workspace-wrapper, build.target, build.target-dir, \
         build.build-dir, build.dep-info-basedir, build.rustflags, build.rustdocflags"
    );
    for table in [
        "profile",
        "target",
        "unstable",
        "patch",
        "source",
        "paths",
        "resolver",
        "host",
        "target-applies-to-host",
    ] {
        let text = format!(r#"{{"{table}": {{}}}}"#);
        assert_eq!(
            refused(&text),
            format!("the cargo configuration sets {table}")
        );
    }
    for key in [
        "rustc",
        "rustc-wrapper",
        "rustc-workspace-wrapper",
        "target",
        "target-dir",
        "build-dir",
        "dep-info-basedir",
        "rustflags",
        "rustdocflags",
    ] {
        let text = format!(r#"{{"build": {{"{key}": "x"}}}}"#);
        assert_eq!(
            refused(&text),
            format!("the cargo configuration sets build.{key}")
        );
    }
}

/// A recorded path passes where its resolved form is the declared one, and its roots are read from the
/// text as written: a link, a `..` step, a `//` root and a relative spelling give other roots than the
/// lane's own, while redundant slashes, `.` steps and a trailing slash give the same.
#[test]
fn a_command_path_counts_by_its_resolved_form() {
    let scratch = Scratch::new("check-command-spelling");
    let evidence = &scratch.0;
    let mut spelled = command(evidence);
    spelled.argv[3] = format!(
        "--dump-error-graph={}/./genmc-join-production.dot",
        evidence.display()
    );
    spelled.argv[4] = root()
        .join("verification/genmc/packages/kernels/../run-join-production/Cargo.toml")
        .display()
        .to_string();
    let mut deeper = parts_of(&root());
    deeper.extend(["verification".to_owned(), "genmc".to_owned()]);
    assert_eq!(
        commanded(evidence, &spelled),
        Ok(Roots {
            graph: evidence.display().to_string(),
            checkout: deeper
        })
    );
    let mut bare = command(evidence);
    bare.argv[3] = evidence
        .join("genmc-join-production.dot")
        .display()
        .to_string();
    let manifest = root().join("verification/genmc/packages/run-join-production/Cargo.toml");
    let shown: Vec<String> = bare
        .argv
        .iter()
        .map(|item| listed_item(item, evidence))
        .collect();
    assert_eq!(
        commanded(evidence, &bare),
        Err(format!(
            "join-production ran [{}], not genmc -rc11 --disable-estimation \
             --dump-error-graph=<EV>/genmc-join-production.dot {}",
            shown.join(", "),
            manifest.display()
        ))
    );
    std::os::unix::fs::symlink(".", evidence.join("here")).expect("the link is made");
    std::os::unix::fs::symlink(root(), evidence.join("checkout")).expect("the link is made");
    let ev = evidence.display().to_string();
    let top = root().display().to_string();
    let dot = "genmc-join-production.dot";
    let run = "verification/genmc/packages/run-join-production/Cargo.toml";
    let plain = format!("{ev}/{dot}");
    let manifest = format!("{top}/{run}");
    let lane = lane_roots(evidence);
    let under = |graph: String, checkout: Vec<String>| Roots { graph, checkout };
    let mut linked = parts_of(evidence);
    linked.push("checkout".to_owned());
    let mut doubled = parts_of(&root());
    doubled[0] = "//".to_owned();
    let cwd = std::env::current_dir().expect("the working directory reads");
    let steps = cwd.components().count() - 1;
    let relative = format!(
        "{}{}/{run}",
        "../".repeat(steps),
        top.trim_start_matches('/')
    );
    let mut upward = vec!["..".to_owned(); steps];
    upward.extend(parts_of(&root()).into_iter().skip(1));
    #[rustfmt::skip]
    let rows: [(&str, String, String, Roots); 9] = [
        ("the lane's spelling", plain.clone(), manifest.clone(), lane.clone()),
        ("a graph through a link", format!("{ev}/here/{dot}"), manifest.clone(), under(format!("{ev}/here"), lane.checkout.clone())),
        ("a manifest through a link", plain.clone(), format!("{ev}/checkout/{run}"), under(ev.clone(), linked)),
        ("a graph with a `..` step", format!("{ev}/sub/../{dot}"), manifest.clone(), under(format!("{ev}/sub/.."), lane.checkout.clone())),
        ("a graph under `//`", format!("/{ev}/{dot}"), manifest.clone(), under(format!("/{ev}"), lane.checkout.clone())),
        ("a manifest under `//`", plain.clone(), format!("/{manifest}"), under(ev.clone(), doubled)),
        ("redundant slashes", format!("{ev}//{dot}"), format!("{top}//verification///genmc/packages/run-join-production/Cargo.toml"), lane.clone()),
        ("`.` steps and a trailing slash", format!("{ev}/./{dot}/"), format!("{top}/./{run}/"), lane.clone()),
        ("a relative manifest", plain, relative, under(ev, upward)),
    ];
    for (row, graph, manifest, wanted) in rows {
        let mut spelled = command(evidence);
        spelled.argv[3] = format!("--dump-error-graph={graph}");
        spelled.argv[4] = manifest;
        assert_eq!(commanded(evidence, &spelled), Ok(wanted), "{row}");
    }
}

/// `relative_to` compares the two texts' roots and components as written: the same root text and the
/// root's components first, with empty and `.` components dropped and nothing resolved.
#[test]
fn relative_to_reads_the_two_texts_alone() {
    #[rustfmt::skip]
    let rows: [(&str, &str, Option<&[&str]>); 10] = [
        ("/a/b/c", "/a", Some(&["b", "c"])),
        ("/a//./b/", "/a/", Some(&["b"])),
        ("/a/b", "/a/b", Some(&[])),
        ("//a/b", "/a", None),
        ("/a/b", "//a", None),
        ("///a/b", "/a", Some(&["b"])),
        ("/a/../b", "/b", None),
        ("/a/../b", "/a", Some(&["..", "b"])),
        ("a/b", "/a", None),
        ("/ab/c", "/a", None),
    ];
    for (path, root, wanted) in rows {
        assert_eq!(
            relative_to(path, root).as_deref(),
            wanted,
            "{path} under {root}"
        );
    }
}

#[test]
fn a_refused_command_names_the_manifest_in_its_normal_form() {
    let scratch = Scratch::new("check-command-manifest");
    let evidence = &scratch.0;
    let Value::Object(mut declared) = declaration() else {
        panic!("the declaration is an object");
    };
    declared.insert(
        "package",
        Value::String("./verification//genmc/packages/kernels".into()),
    );
    let record = parse(r#"{"binary": {"path": "/g"}, "rustc": {"name": "n", "toolchain": "/t"}}"#)
        .expect("JSON");
    let result = check_command(
        &root(),
        "join-production",
        &Value::Object(declared),
        &record,
        &["x".to_owned()],
        &Object::new(),
        evidence,
        Site::Lane,
    );
    let Err(Error::Refusal(refusal)) = result else {
        panic!("a refusal, not {result:?}");
    };
    let manifest = root().join("verification/genmc/packages/run-join-production/Cargo.toml");
    assert_eq!(
        refusal
            .reason()
            .replace(&evidence.display().to_string(), "<EV>"),
        format!(
            "join-production ran ['x'], not genmc -rc11 --disable-estimation \
             --dump-error-graph=<EV>/genmc-join-production.dot {}",
            manifest.display()
        )
    );
}

#[test]
fn a_graph_path_that_loops_is_a_loop_error() {
    let scratch = Scratch::new("check-command-loop");
    let evidence = &scratch.0;
    let graph = evidence.join("genmc-join-production.dot");
    std::os::unix::fs::symlink(&graph, &graph).expect("the link is made");
    let record = parse(
        r#"{"binary": {"path": "/genmc/build/bin/genmc"}, "rustc": {"name": "n", "toolchain": "/t"}}"#,
    )
    .expect("JSON");
    let good = command(evidence);
    let result = check_command(
        &root(),
        "join-production",
        &declaration(),
        &record,
        &good.argv,
        &good.env,
        evidence,
        Site::Lane,
    );
    assert!(matches!(result, Err(Error::Loop(_))), "{result:?}");
    let outside = check_command(
        &root(),
        "join-production",
        &packaged("/kernels/pkg"),
        &record,
        &good.argv,
        &good.env,
        evidence,
        Site::Lane,
    );
    assert!(matches!(outside, Err(Error::Loop(_))), "{outside:?}");
}

/// The admitted `target` table admits no other shaping entry beside it, and the same value under
/// another table is that table's entry.
#[test]
fn the_admitted_target_table_admits_nothing_beside_it() {
    let target = r#"{"cfg(target_arch = \"aarch64\")": {"rustflags": ["-C", "target-feature=+lse"], "rustdocflags": ["-C", "target-feature=+lse"]}}"#;
    for (beside, reason) in [
        (r#""profile": {}"#, "the cargo configuration sets profile"),
        (
            r#""build": {"rustflags": []}"#,
            "the cargo configuration sets build.rustflags",
        ),
        (
            r#""env": {"RUSTFLAGS": "x"}"#,
            "the cargo configuration sets env.RUSTFLAGS",
        ),
    ] {
        let text = format!(r#"{{"target": {target}, {beside}}}"#);
        assert_eq!(refused(&text), reason, "{beside}");
    }
    assert_eq!(
        refused(&format!(r#"{{"unstable": {target}}}"#)),
        "the cargo configuration sets unstable"
    );
}

/// The manifest is built on the resolved root, so a root named through a link admits the case's own
/// command with the checkout's own roots, and so does an absolute package under the root. An absolute
/// package outside the root, under `/` or `//`, is a value error with the manifest in its normal form and
/// the resolved root, behind a link loop at the root and ahead of the argument count, the declared
/// options and a NUL in an argument, each of which the lane's own package reaches. A root that is the
/// manifest itself leaves no part of the checkout, and so does a manifest argument of as many parts as
/// the manifest has under the root, or fewer: two links to manifests under a root of the case's own,
/// both in its scratch directory, give the same empty checkout. The value error writes an assigned and
/// an unassigned code point of the manifest as they are, a root byte outside UTF-8 as its surrogate
/// escape, each path between the quotes its text calls for, and the root `/` as `'/'`. An absolute
/// package under the root with a `..` step behind the root's components is no value error and ends in
/// the refusal that names the manifest with that step.
#[test]
fn the_manifest_stands_under_the_resolved_root_with_the_packages_own_root() {
    let scratch = Scratch::new("check-command-root");
    let evidence = &scratch.0;
    let link = evidence.join("checkout");
    std::os::unix::fs::symlink(root(), &link).expect("the link is made");
    let record = parse(
        r#"{"binary": {"path": "/genmc/build/bin/genmc"}, "rustc": {"name": "nightly-2026-07-27", "toolchain": "/toolchain"}}"#,
    )
    .expect("JSON");
    let good = command(evidence);
    let check = |root: &Path, declared: &Value, argv: &[String]| {
        check_command(
            root,
            "join-production",
            declared,
            &record,
            argv,
            &good.env,
            evidence,
            Site::Lane,
        )
    };
    let roots = |result: Result<Roots, Error>| match result {
        Ok(roots) => roots,
        other => panic!("the declared command, not {other:?}"),
    };
    let valued = |result: Result<Roots, Error>| match result {
        Err(Error::Value(reason)) => reason,
        other => panic!("a value error, not {other:?}"),
    };
    assert_eq!(
        roots(check(&link, &declaration(), &good.argv)),
        lane_roots(evidence)
    );
    let under = format!("{}/verification/genmc/packages/kernels", root().display());
    assert_eq!(
        roots(check(&root(), &packaged(&under), &good.argv)),
        lane_roots(evidence)
    );
    assert_eq!(
        roots(check(&link, &packaged(&under), &good.argv)),
        lane_roots(evidence)
    );
    let mut through = good.argv.clone();
    through[4] = format!(
        "{}/verification/genmc/packages/run-join-production/Cargo.toml",
        link.display()
    );
    let linked = format!("{}/verification/genmc/packages/kernels", link.display());
    assert_eq!(
        valued(check(&link, &packaged(&linked), &through)),
        outside(&through[4])
    );
    assert_eq!(
        valued(check(
            Path::new("/"),
            &packaged("//kernels/pkg"),
            &good.argv
        )),
        "'//kernels/run-join-production/Cargo.toml' is not in the subpath of '/' OR one path is \
         relative and the other is absolute."
    );
    let looped = evidence.join("looped");
    std::os::unix::fs::symlink(&looped, &looped).expect("the link is made");
    assert!(matches!(
        check(&looped, &packaged("/kernels/pkg"), &good.argv),
        Err(Error::Loop(_))
    ));
    let manifest = evidence.join("run-join-production/Cargo.toml");
    let mut itself = good.argv.clone();
    itself[4] = manifest.display().to_string();
    let own = format!("{}/pkg", evidence.display());
    assert_eq!(
        roots(check(&manifest, &packaged(&own), &itself)),
        Roots {
            graph: evidence.display().to_string(),
            checkout: Vec::new()
        }
    );
    #[rustfmt::skip]
    let spelled = [
        ("///kernels/pkg", outside("/kernels/run-join-production/Cargo.toml")),
        ("/kernels/./x//pkg", outside("/kernels/x/run-join-production/Cargo.toml")),
        ("/ker'nels/pkg", format!(
            "\"/ker'nels/run-join-production/Cargo.toml\" is not in the subpath of {} OR one path is \
             relative and the other is absolute.",
            quoted_root()
        )),
    ];
    for (package, wanted) in spelled {
        assert_eq!(
            valued(check(&root(), &packaged(package), &good.argv)),
            wanted,
            "{package}"
        );
    }
    let assigned = format!(
        "'/k\u{e9}r/run-join-production/Cargo.toml' is not in the subpath of {} OR one path is relative \
         and the other is absolute.",
        quoted_root()
    );
    assert_eq!(
        valued(check(&root(), &packaged("/k\u{e9}r/pkg"), &good.argv)),
        assigned
    );
    let unassigned = format!(
        "'/k\u{378}r/run-join-production/Cargo.toml' is not in the subpath of {} OR one path is \
         relative and the other is absolute.",
        quoted_root()
    );
    assert_eq!(
        valued(check(&root(), &packaged("/k\u{378}r/pkg"), &good.argv)),
        unassigned
    );
    let unnamed = evidence.join(std::ffi::OsStr::from_bytes(b"\xff"));
    fs::create_dir(&unnamed).expect("the directory is made");
    let prefix = Text::from(format!("{}/", evidence.display())).repr();
    let (opened, quote) = prefix.split_at(prefix.len() - 1);
    assert_eq!(
        valued(check(&unnamed, &packaged("/kernels/pkg"), &good.argv)),
        format!(
            "'/kernels/run-join-production/Cargo.toml' is not in the subpath of {opened}\\udcff{quote} \
             OR one path is relative and the other is absolute."
        )
    );
    let stepped = format!(
        "{}/verification/genmc/x/../packages/kernels",
        root().display()
    );
    let refused = |result: Result<Roots, Error>| match result {
        Err(Error::Refusal(refusal)) => refusal.reason().to_owned(),
        other => panic!("a refusal, not {other:?}"),
    };
    let reason = refused(check(&root(), &packaged(&stepped), &good.argv));
    assert!(
        reason.ends_with(&format!(
            " {}/verification/genmc/x/../packages/run-join-production/Cargo.toml",
            root().display()
        )),
        "{reason}"
    );
    let top = evidence.join("top");
    fs::create_dir(&top).expect("the directory is made");
    let written = parts_of(evidence).len() + 1;
    for count in [written, written + 1] {
        let parents = vec!["d"; count - 2].join("/");
        let target = top.join(format!("{parents}/run-join-production/Cargo.toml"));
        let short = evidence.join(format!("m{count}"));
        std::os::unix::fs::symlink(&target, &short).expect("the link is made");
        let deep = packaged(&format!("{parents}/pkg"));
        let mut linked = good.argv.clone();
        linked[4] = short.display().to_string();
        assert_eq!(
            roots(check(&top, &deep, &linked)),
            Roots {
                graph: evidence.display().to_string(),
                checkout: Vec::new()
            },
            "a manifest argument of {written} parts under a depth of {count}"
        );
        let mut full = good.argv.clone();
        full[4] = target.display().to_string();
        assert_eq!(
            roots(check(&top, &deep, &full)),
            Roots {
                graph: evidence.display().to_string(),
                checkout: parts_of(&top)
            },
            "the full manifest under a depth of {count}"
        );
    }
    let mut one = good.argv.clone();
    one[4] = "/kernels/run-join-production/Cargo.toml".to_owned();
    assert_eq!(
        valued(check(&root(), &packaged("/kernels/pkg"), &one)),
        outside("/kernels/run-join-production/Cargo.toml")
    );
    let mut two = good.argv.clone();
    two[4] = "//kernels/run-join-production/Cargo.toml".to_owned();
    assert_eq!(
        valued(check(&root(), &packaged("//kernels/pkg"), &two)),
        outside("//kernels/run-join-production/Cargo.toml")
    );
    let Value::Object(mut unoptioned) = packaged("/kernels/pkg") else {
        panic!("the declaration is an object");
    };
    unoptioned.remove("options");
    let mut nul = good.argv.clone();
    nul[3] = nul[3].replacen("/genmc-", "/bad\0/../genmc-", 1);
    #[rustfmt::skip]
    let rows: [(&str, Vec<String>, Value); 3] = [
        ("one argument", vec!["x".to_owned()], packaged("/kernels/pkg")),
        ("no options", one.clone(), Value::Object(unoptioned)),
        ("a NUL in an argument", nul.clone(), packaged("/kernels/pkg")),
    ];
    for (row, argv, declared) in rows {
        assert_eq!(
            valued(check(&root(), &declared, &argv)),
            outside("/kernels/run-join-production/Cargo.toml"),
            "{row}"
        );
    }
    assert_eq!(
        valued(check(&root(), &declaration(), &nul)),
        "embedded null byte"
    );
    assert!(matches!(
        check(&root(), &declaration(), &["x".to_owned()]),
        Err(Error::Refusal(_))
    ));
    let mut bare = declaration();
    if let Value::Object(declared) = &mut bare {
        declared.remove("options");
    }
    assert!(matches!(
        check(&root(), &bare, &good.argv),
        Err(Error::Key(_))
    ));
}

/// A recorded path with a NUL byte is a value error, and a toolchain with a lone surrogate pins a
/// RUSTC that holds the surrogate, which a recorded `\ud800` spelled in ASCII is not.
#[test]
fn a_command_compares_the_values_it_was_given() {
    let scratch = Scratch::new("check-command-values");
    let evidence = &scratch.0;
    let record = |toolchain: &str| {
        parse(&format!(
            r#"{{"binary": {{"path": "/genmc/build/bin/genmc"}}, "rustc": {{"name": "nightly-2026-07-27", "toolchain": "{toolchain}"}}}}"#
        ))
        .expect("JSON")
    };
    let check = |record: &Value, command: &Command| {
        check_command(
            &root(),
            "join-production",
            &declaration(),
            record,
            &command.argv,
            &command.env,
            evidence,
            Site::Lane,
        )
    };
    for at in [3, 4] {
        let mut nul = command(evidence);
        nul.argv[at] = nul.argv[at].replacen("/genmc", "/bad\0/../genmc", 1);
        assert!(nul.argv[at].contains('\0'), "{at}");
        match check(&record("/toolchain"), &nul) {
            Err(Error::Value(reason)) => assert_eq!(reason, "embedded null byte"),
            other => panic!("a value error, not {other:?}"),
        }
    }
    let mut ascii = command(evidence);
    ascii
        .env
        .insert("RUSTC", Value::String("\\ud800/bin/rustc".into()));
    match check(&record("\\ud800"), &ascii) {
        Err(Error::Refusal(refusal)) => assert_eq!(
            refusal.reason(),
            "join-production ran with {'CASE': 'join-production', 'RUSTUP_TOOLCHAIN': \
'nightly-2026-07-27', 'RUSTC': '\\\\ud800/bin/rustc', 'RUSTC_WRAPPER': '', 'RUSTC_WORKSPACE_WRAPPER': ''}, \
not {'CASE': 'join-production', 'RUSTUP_TOOLCHAIN': 'nightly-2026-07-27', 'RUSTC': '\\ud800/bin/rustc', \
'RUSTC_WRAPPER': '', 'RUSTC_WORKSPACE_WRAPPER': ''}"
        ),
        other => panic!("a refusal, not {other:?}"),
    }
}

/// A NUL byte in a recorded path is a value error where the resolution looks its name up: in a
/// component the walk reads, and in the resolved path. A component behind a link whose target leads
/// back to that link is kept unread, so a NUL there is cancelled with its component by a later `..`,
/// and the command is the declared one. Each row is the graph argument under the evidence directory,
/// which holds the self-link `loop`, the two-link loop `a` and `b`, `to-loop` to the self-link and
/// `here` to the directory itself. Of two components with a NUL the first decides.
#[test]
fn a_nul_in_a_recorded_path_counts_where_the_resolution_looks_its_name_up() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new("check-command-nul");
    let evidence = &scratch.0;
    for (target, link) in [
        ("loop", "loop"),
        ("b", "a"),
        ("a", "b"),
        ("loop", "to-loop"),
        (".", "here"),
    ] {
        symlink(target, evidence.join(link)).expect("the link is made");
    }
    let checked = |at: usize, argument: String| {
        let mut command = command(evidence);
        command.argv[at] = argument;
        match check_command(
            &root(),
            "join-production",
            &declaration(),
            &parse(
                r#"{"binary": {"path": "/genmc/build/bin/genmc"}, "rustc": {"name": "nightly-2026-07-27", "toolchain": "/toolchain"}}"#,
            )
            .expect("JSON"),
            &command.argv,
            &command.env,
            evidence,
            Site::Lane,
        ) {
            Ok(_) => None,
            Err(Error::Value(reason)) => Some(reason),
            other => panic!("the declared command or a value error, not {other:?}"),
        }
    };
    let dot = "genmc-join-production.dot";
    let nul = Some("embedded null byte".to_owned());
    #[rustfmt::skip]
    let rows = [
        ("the graph as written", format!("/{dot}"), None),
        ("through the self-link and back", format!("/loop/../{dot}"), None),
        ("a NUL part after the self-link, cancelled", format!("/loop/x\0y/../../{dot}"), None),
        ("a NUL part with no self-link, cancelled", format!("/x\0y/../{dot}"), nul.clone()),
        ("a NUL part after the self-link, kept", "/loop/../x\0y".to_owned(), nul.clone()),
        ("a NUL part after the self-link that .. has left, cancelled", format!("/loop/../x\0y/../{dot}"), None),
        ("a NUL part before the self-link, cancelled", format!("/x\0y/../loop/../{dot}"), nul.clone()),
        ("a NUL part after a two-link loop, cancelled", format!("/a/x\0y/../../{dot}"), None),
        ("a NUL part after a link to the self-link, cancelled", format!("/to-loop/x\0y/../../{dot}"), None),
        ("a NUL part after a link that resolves, cancelled", format!("/here/x\0y/../{dot}"), nul.clone()),
        ("a NUL part after a missing part, cancelled", format!("/missing/x\0y/../../{dot}"), nul.clone()),
        ("a NUL alone as the part after the self-link, cancelled", format!("/loop/\0/../../{dot}"), None),
        ("the self-link twice and a NUL part, cancelled", format!("/loop/loop/x\0y/../../../{dot}"), None),
        ("two NUL parts, the first read and the second behind the self-link", format!("/x\0y/../loop/z\0w/../../{dot}"), nul.clone()),
        ("two NUL parts behind the self-link, both cancelled", format!("/loop/x\0y/../z\0w/../../{dot}"), None),
    ];
    for (row, rest, wanted) in rows {
        let argument = format!("--dump-error-graph={}{rest}", evidence.display());
        assert_eq!(checked(3, argument), wanted, "{row}");
    }
    assert_eq!(
        checked(3, format!("--dump-error-graph=x\0y/../{dot}")),
        nul,
        "a relative NUL part"
    );
    let manifest = root().join("verification/genmc/packages/run-join-production/Cargo.toml");
    let up = "/..".repeat(evidence.components().count() - 1);
    let through = |part: &str| {
        format!(
            "{}/loop{part}/..{up}{}",
            evidence.display(),
            manifest.display()
        )
    };
    assert_eq!(
        checked(4, through("")),
        None,
        "the manifest through the self-link"
    );
    assert_eq!(
        checked(4, through("/x\0y/..")),
        None,
        "the manifest with a NUL part after the self-link, cancelled"
    );
    assert_eq!(
        checked(4, format!("{}/loop/../x\0y", evidence.display())),
        nul,
        "the manifest with a NUL part after the self-link, kept"
    );
}

/// The graph argument is the declared graph where the two resolved spellings are equal byte for byte.
/// A link whose target leads to a self-link and then spells the graph's absolute path leaves that path
/// unread, with the slashes the target gives it: behind one slash or three it resolves to the graph,
/// and behind exactly two it keeps the root `//`, which is another path, with or without a cancelled
/// NUL part after the link.
#[test]
fn a_graph_argument_under_a_double_slash_root_is_not_the_declared_graph() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new("check-command-root");
    let evidence = &scratch.0;
    let graph = evidence.join("genmc-join-production.dot");
    symlink("loop", evidence.join("loop")).expect("the link is made");
    for (link, slashes) in [("single", ""), ("bridge", "/"), ("triple", "//")] {
        let target = format!("loop/{slashes}{}", graph.display());
        symlink(target, evidence.join(link)).expect("the link is made");
    }
    let checked = |rest: &str| {
        let mut command = command(evidence);
        command.argv[3] = format!("--dump-error-graph={}{rest}", evidence.display());
        commanded(evidence, &command)
            .map(|roots| roots.graph)
            .map_err(|reason| {
                reason
                    .split_once(", not genmc ")
                    .map(|(_, declared)| declared.to_owned())
            })
    };
    let manifest = root().join("verification/genmc/packages/run-join-production/Cargo.toml");
    let declared = Some(format!(
        "-rc11 --disable-estimation --dump-error-graph=<EV>/genmc-join-production.dot {}",
        manifest.display()
    ));
    let ev = evidence.display().to_string();
    for (rest, graph) in [
        ("/single", ev.clone()),
        ("/triple", ev.clone()),
        ("/single/x\0y/..", format!("{ev}/single/x\0y")),
    ] {
        assert_eq!(checked(rest), Ok(graph), "{rest:?}");
    }
    for rest in ["/bridge", "/bridge/x\0y/.."] {
        assert_eq!(checked(rest), Err(declared.clone()), "{rest:?}");
    }
}
