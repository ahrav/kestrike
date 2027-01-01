//! The cases run [`identity`] over four stand-in tools in a scratch directory and hold it to the record
//! and the pin lines it writes, the tools it starts, the first error that ends it and what stands
//! behind that error.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::identity::{Paths, Shard, identity, identity_within};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::refusal::{Code, Error, tool_failure};
use crate::install_digest::DigestError;
use crate::json::{self, Object, Value};
use crate::ownership::real_uid;
use crate::paths::tests::Scratch;
use crate::process::{self, Leader};
use crate::python::hexdigest;
use crate::text::Text;

const JAVA: &str =
    "#!/bin/sh\necho java >> \"${0%/*}/../../ran\"\necho 'openjdk 21' >&2\necho 'build 21+7' >&2\n";
const NODE: &str = "#!/bin/sh\necho node >> \"${0%/*}/../../ran\"\necho v24\n";
const QUINT: &str = "#!/bin/sh\necho quint >> \"${0%/*}/../../../ran\"\necho 0.33.0\n";
const APALACHE: &str = "#!/bin/sh\nexec java\n";
const TAG: &str = "exports.DEFAULT_APALACHE_VERSION_TAG = '0.62.1';\n";
const TAG_FILE: &str = "npm/node_modules/@informalsystems/quint/dist/src/apalache.js";
const REGISTRY: &str = "{\"workers\": 2}\n";
const HOST: &str = "host-20261204T112307Z-9f2c61ab";
const GITHUB: Variables = [Some("42"), Some("3"), None];
const HOSTED: Variables = [None, None, Some(HOST)];

/// The values of `GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT` and `QUINT_HOST_RUN`.
type Variables = [Option<&'static str>; 3];

/// The four stand-in tools with their install trees, a checkout's top that holds a registry, and the
/// arguments of one call.
struct Made {
    scratch: Scratch,
    paths: [OsString; 5],
    shard: Option<(usize, Variables)>,
    environ: Environ,
    listing: fn() -> Result<Object, Error>,
}

fn listed() -> Result<Object, Error> {
    let mut models = Object::new();
    for (name, digest) in [
        ("quint/b.qnt", "22"),
        ("Cargo.toml", "33"),
        ("quint/a.qnt", "11"),
    ] {
        models.insert(name, Value::String(digest.into()));
    }
    Ok(models)
}

fn written(path: &Path, bytes: &[u8]) {
    let parent = path.parent().expect("a file below the scratch directory");
    fs::create_dir_all(parent).expect("the directory is made");
    fs::write(path, bytes).expect("the file is written");
}

fn made() -> Made {
    let scratch = Scratch::new("judge-quint-identity");
    let made = Made {
        paths: [
            "jdk/bin/java",
            "node/bin/node",
            "dist",
            "npm/node_modules/.bin/quint",
            "evidence",
        ]
        .map(|below| scratch.0.join(below).into_os_string()),
        shard: None,
        environ: vec![("PATH".into(), "/usr/bin:/bin".into())],
        listing: listed,
        scratch,
    };
    for (below, text) in [
        ("jdk/bin/java", JAVA),
        ("node/bin/node", NODE),
        ("dist/bin/apalache-mc", APALACHE),
        ("npm/node_modules/.bin/quint", QUINT),
    ] {
        made.tool(below, text);
    }
    for (below, text) in [
        ("jdk/release", "21\n"),
        ("dist/lib/apalache.jar", "jar"),
        (TAG_FILE, TAG),
        ("top/verification/quint/expected.json", REGISTRY),
    ] {
        written(&made.at(below), text.as_bytes());
    }
    made
}

/// The digest of an install tree of these files, each a path with its text, executable where the text
/// starts a shell, in the order of their paths.
fn tree(files: &[(&str, &str)]) -> String {
    let line = |(path, text): &(&str, &str)| {
        let mode = if text.starts_with("#!") { "x" } else { "-" };
        format!("{mode} {} {path}\n", hexdigest(text.as_bytes()))
    };
    hexdigest(files.iter().map(line).collect::<String>().as_bytes())
}

/// The digests of the trees that [`made`] stages: the JDK's, Node.js's, Apalache's and that of the
/// `node_modules` tree.
fn trees() -> [String; 4] {
    [
        tree(&[("bin/java", JAVA), ("release", "21\n")]),
        tree(&[("bin/node", NODE)]),
        tree(&[("bin/apalache-mc", APALACHE), ("lib/apalache.jar", "jar")]),
        tree(&[
            (".bin/quint", QUINT),
            ("@informalsystems/quint/dist/src/apalache.js", TAG),
        ]),
    ]
}

fn judge() -> &'static str {
    crate::judges::digest("judge_quint").expect("the judge's digest")
}

impl Made {
    fn at(&self, below: &str) -> PathBuf {
        self.scratch.0.join(below)
    }

    fn tool(&self, below: &str, text: &str) {
        let path = self.at(below);
        fs::create_dir_all(path.parent().expect("a tool's directory")).expect("it is made");
        let _ = fs::remove_file(&path);
        script(&path, text);
    }

    fn ended(&self, limit: Option<Duration>) -> Result<(), Error> {
        let [java, node, apalache, quint, evidence] = &self.paths;
        let paths = Paths {
            java,
            node,
            apalache,
            quint,
            evidence,
        };
        let (index, variables) = self.shard.unwrap_or_default();
        let [run_id, attempt, host] = variables.map(|value| value.map(Text::from));
        let shard = self.shard.map(|_| Shard {
            index,
            run_id: run_id.as_ref(),
            attempt: attempt.as_ref(),
            host: host.as_ref(),
        });
        let (top, listing) = (self.at("top"), (self.listing)());
        let listing = match &listing {
            Ok(listing) => Ok(listing),
            Err(_) => (self.listing)().map(|_| unreachable!("the listing fails each time")),
        };
        match limit {
            None => identity(&top, &paths, shard.as_ref(), listing, &self.environ),
            Some(limit) => {
                identity_within(&top, &paths, shard.as_ref(), listing, &self.environ, limit)
            }
        }
    }

    /// Runs the identity, which passes, and reads the record it wrote.
    fn record(&self) -> Object {
        self.ended(None).expect("the identity is written");
        let text = self.text("identity.json");
        match json::parse_unique(&text) {
            Ok(Value::Object(record)) => record,
            other => panic!("{other:?} is no record"),
        }
    }

    /// Runs the identity, which fails, and words its error: the class with the errno of a system error
    /// or with the error's own text, where `{top}` stands for the scratch directory.
    fn refusal(&self) -> String {
        self.worded(&self.ended(None).expect_err("the identity fails"))
    }

    fn worded(&self, error: &Error) -> String {
        let class = match error {
            Error::Refusal(refusal) => {
                assert_eq!(refusal.code(), Code::ToolFailure, "{refusal:?}");
                "refused"
            }
            Error::Os(error) => return format!("os: {:?}", errno(error)),
            Error::Value(_) => "value",
            Error::Index(_) => "index",
            Error::Loop(_) => "loop",
            other => panic!("another class: {other:?}"),
        };
        let top = self.scratch.0.to_str().expect("a UTF-8 path");
        format!("{class}: {error}").replace(top, "{top}")
    }

    fn text(&self, name: &str) -> String {
        let path = self.at("evidence").join(name);
        fs::read_to_string(path).expect("the evidence file reads")
    }

    fn ran(&self) -> String {
        let ran = fs::read_to_string(self.at("ran")).unwrap_or_default();
        ran.lines().collect::<Vec<_>>().join(" ")
    }

    fn wrote_nothing(&self) -> bool {
        fs::symlink_metadata(self.at("evidence")).is_err()
    }
}

fn errno(error: &io::Error) -> Option<i32> {
    match error
        .get_ref()
        .and_then(|held| held.downcast_ref::<DigestError>())
    {
        None => error.raw_os_error(),
        Some(DigestError::Entry(entry)) => entry.error().raw_os_error(),
        Some(DigestError::Walk { error, .. }) => error.raw_os_error(),
        Some(held) => panic!("{held} is no system error"),
    }
}

/// `at` is the member of `record` at a path of names.
fn at<'r>(record: &'r Object, path: &[&str]) -> &'r Value {
    let (first, rest) = path.split_first().expect("a path of one name or more");
    let value = record
        .get(first)
        .unwrap_or_else(|| panic!("no member {first}"));
    match (rest, value) {
        ([], value) => value,
        (rest, Value::Object(object)) => at(object, rest),
        (_, other) => panic!("{other:?} is no object"),
    }
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

/// The record's members stand in sorted order at an indent of two. The pin lines name each tool, then
/// each listed file under `quint/` in the listing's order, then the judge's own sources.
#[test]
fn the_identity_records_each_tool_s_path_version_and_tree_and_the_listing() {
    let made = made();
    made.ended(None).expect("the identity is written");
    let ([jdk, node, dist, modules], judge) = (trees(), judge());
    let top = made.scratch.0.to_str().expect("a UTF-8 path");
    let record = format!(
        r#"{{
  "apalache": {{
    "install": {{
      "files": 2,
      "sha256": "{dist}"
    }},
    "path": "{top}/dist"
  }},
  "java": {{
    "install": {{
      "files": 2,
      "sha256": "{jdk}"
    }},
    "path": "{top}/jdk/bin/java",
    "version": "openjdk 21"
  }},
  "models": {{
    "Cargo.toml": "33",
    "judge_quint": "{judge}",
    "quint/a.qnt": "11",
    "quint/b.qnt": "22"
  }},
  "node": {{
    "install": {{
      "files": 1,
      "sha256": "{node}"
    }},
    "path": "{top}/node/bin/node",
    "version": "v24"
  }},
  "quint": {{
    "apalache": "0.62.1",
    "install": {{
      "files": 2,
      "sha256": "{modules}"
    }},
    "path": "{top}/npm/node_modules/.bin/quint",
    "version": "0.33.0"
  }}
}}
"#
    );
    assert_eq!(made.text("identity.json"), record);
    let pins = format!(
        "- openjdk 21 at {top}/jdk/bin/java; install sha256 {jdk}\n\
         - node v24 at {top}/node/bin/node; install sha256 {node}\n\
         - apalache at {top}/dist; install sha256 {dist}\n\
         - quint 0.33.0; node_modules sha256 {modules}\n\
         - model or runner quint/b.qnt sha256 22\n\
         - model or runner quint/a.qnt sha256 11\n\
         - crates/kestrike-tools/src/judge_quint sha256 {judge}\n"
    );
    assert_eq!(made.text("pins.txt"), pins);
    assert_eq!(made.ran(), "java node quint");
    // The trees decide what the two lines of machine code name, whatever host writes them.
    let declared = format!(
        r#"{{"java": {{"aarch64": {{"install": "{jdk}"}}}}, "node": {{"aarch64": {{"install": "{node}"}}}}}}"#
    );
    written(
        &made.at("top/verification/quint/expected.json"),
        declared.as_bytes(),
    );
    made.ended(None).expect("the identity is written");
    assert_eq!(made.text("identity.json"), record);
    let named = pins
        .replace("- openjdk 21 at", "- openjdk 21 for aarch64 at")
        .replace("- node v24 at", "- node v24 for aarch64 at");
    assert_eq!(made.text("pins.txt"), named);
}

/// A shard's record names its run by the run's own variables, and a host run binds the registry too.
#[test]
fn a_shard_identity_names_its_run_by_kind() {
    let mut made = made();
    let top = made.scratch.0.display().to_string();
    let ends = format!(
        r#""output": "{top}/evidence/quint", "executable": "{top}/npm/node_modules/.bin/quint"}}"#
    );
    let registry = hexdigest(REGISTRY.as_bytes());
    for (run, named) in [
        (
            GITHUB,
            r#""ci": {"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "3"}"#.to_owned(),
        ),
        (
            HOSTED,
            format!(r#""host": {{"QUINT_HOST_RUN": "{HOST}"}}, "registry": "{registry}""#),
        ),
    ] {
        made.shard = Some((1, run));
        let wanted = json::parse(&format!(r#"{{"index": 1, {named}, {ends}"#));
        let wanted = json::line_sorted(&wanted.expect("a shard"));
        assert_eq!(json::line_sorted(at(&made.record(), &["shard"])), wanted);
    }
    made.shard = None;
    made.environ.push(("GITHUB_RUN_ID".into(), "42".into()));
    assert!(made.record().get("shard").is_none());
}

#[test]
fn a_shard_under_no_one_run_is_refused_before_a_tool_runs() {
    let mut made = made();
    made.listing = || Err(tool_failure("the listing's own refusal".to_owned()));
    let neither = "refused: Quint shards require a GitHub run and attempt";
    let both = "refused: Quint shards name one run: QUINT_HOST_RUN is set beside GITHUB_RUN_ID";
    for (variables, lead) in [
        ([None, None, None], neither),
        ([Some("42"), Some(HOST), None], neither),
        ([Some("42"), None, Some(HOST)], both),
        (
            [None, None, Some("42")],
            "refused: QUINT_HOST_RUN holds '42'",
        ),
    ] {
        made.shard = Some((0, variables));
        let refusal = made.refusal();
        assert!(refusal.starts_with(lead), "{refusal}");
    }
    assert_eq!(made.ran(), "");
    assert!(made.wrote_nothing());
}

/// A tool's text is its standard output and then its standard error, stripped at both ends, whatever
/// its exit status; Java's is the first line of that text.
#[test]
fn a_tool_s_version_is_its_stripped_output_then_its_error() {
    let made = made();
    for (words, whole, first) in [
        (r"printf 'e\n' >&2; printf ' o\r\n'; exit 3", "o\ne", "o"),
        (r"printf '\n\t a b \n\n'", "a b", "a b"),
        (r"printf 'a\rb\n'", "a\nb", "a"),
        (r"printf 'a\342\200\250b'", "a\u{2028}b", "a"),
        (r"printf 'a\013b'", "a\u{b}b", "a"),
        (":", "", ""),
    ] {
        let tool = format!("#!/bin/sh\n{words}\n");
        made.tool("jdk/bin/java", &tool);
        made.tool("node/bin/node", &tool);
        made.tool("npm/node_modules/.bin/quint", &tool);
        let record = made.record();
        for (tool, version) in [("java", first), ("node", whole), ("quint", whole)] {
            assert_eq!(at(&record, &[tool, "version"]), &text(version), "{words}");
        }
    }
    for words in [
        r"printf '\377'",
        r"printf 'a\303' >&2",
        r"printf '\303'; printf '\251' >&2",
    ] {
        made.tool("node/bin/node", &format!("#!/bin/sh\n{words}\n"));
        let refusal = made.refusal();
        assert!(
            refusal.starts_with("value: {top}/node/bin/node --version writes"),
            "{refusal}"
        );
    }
}

/// Each tool starts with the given environment alone, the null device as its standard input and one
/// argument.
#[test]
fn each_tool_starts_with_the_given_environment_and_one_argument() {
    let mut made = made();
    made.environ.push(("GIVEN".into(), "value".into()));
    let words = "read line && line=held; set -- \"$#\" \"$1\" \"$GIVEN\" \"${HOME-none}\"\n\
                 echo \"$* ${line:-empty}\"";
    let tool = format!("#!/bin/sh\n{words}\n");
    for below in [
        "jdk/bin/java",
        "node/bin/node",
        "npm/node_modules/.bin/quint",
    ] {
        made.tool(below, &tool);
    }
    let record = made.record();
    for (tool, flag) in [
        ("java", "-version"),
        ("node", "--version"),
        ("quint", "--version"),
    ] {
        let version = format!("1 {flag} value none empty");
        assert_eq!(at(&record, &[tool, "version"]), &text(&version));
    }
}

#[test]
fn a_tool_that_cannot_start_ends_the_identity_behind_the_tools_ahead_of_it() {
    let quint = "npm/node_modules/.bin/quint";
    for (tool, ran) in [
        ("jdk/bin/java", ""),
        ("node/bin/node", "java"),
        (quint, "java node"),
    ] {
        let made = made();
        fs::remove_file(made.at(tool)).expect("the tool leaves");
        assert_eq!(
            made.refusal(),
            format!("os: {:?}", Some(libc::ENOENT)),
            "{tool}"
        );
        assert_eq!(made.ran(), ran);
        assert!(made.wrote_nothing());
    }
    let made = made();
    let node = made.at("node/bin/node");
    made.tool("node/bin/node", "no program\n");
    assert_eq!(made.refusal(), format!("os: {:?}", Some(libc::ENOEXEC)));
    if real_uid() != 0 {
        fs::set_permissions(node, fs::Permissions::from_mode(0o644)).expect("the mode is set");
        assert_eq!(made.refusal(), format!("os: {:?}", Some(libc::EACCES)));
    }
}

/// The first assignment of the tag in the installed Quint names the Apalache it launches.
#[test]
fn the_launched_apalache_is_the_first_tag_of_its_file_or_null() {
    let made = made();
    let file = made.at(TAG_FILE);
    let two = "DEFAULT_APALACHE_VERSION_TAG = 'a'; DEFAULT_APALACHE_VERSION_TAG = 'b'";
    for (source, tag) in [
        (two, text("a")),
        ("DEFAULT_APALACHE_VERSION_TAG = \"a\"", Value::Null),
        ("DEFAULT_APALACHE_VERSION_TAG = ''", Value::Null),
        ("", Value::Null),
        ("DEFAULT_APALACHE_VERSION_TAG = 'a\r\nb'", text("a\nb")),
    ] {
        fs::write(&file, source).expect("the file is written");
        assert_eq!(at(&made.record(), &["quint", "apalache"]), &tag, "{source}");
    }
    fs::write(&file, b"\xff").expect("the file is written");
    assert!(made.refusal().starts_with("value: "));
    fs::rename(&file, made.at("moved")).expect("the file moves");
    assert_eq!(made.refusal(), format!("os: {:?}", Some(libc::ENOENT)));
    symlink(made.at("moved"), &file).expect("the link is made");
    let linked = "refused: @informalsystems/quint/dist/src/apalache.js is a symbolic link";
    assert_eq!(made.refusal(), linked);
}

/// The JDK's, Node.js's and Apalache's trees are those of the resolved paths, and the `node_modules`
/// tree lies two names above Quint's path as given. The record holds the given paths of the three
/// tools and Apalache's resolved one.
#[test]
fn each_tree_is_found_from_its_tool_s_path() {
    let mut made = made();
    for (link, target) in [
        ("java", "jdk/bin/java"),
        ("node-link", "node"),
        ("apalache", "dist"),
    ] {
        symlink(target, made.at(link)).expect("the link is made");
    }
    let dotted = made.at("npm/./node_modules//.bin/quint");
    made.paths[0] = made.at("java").into();
    made.paths[1] = made.at("node-link/bin/node").into();
    made.paths[2] = made.at("apalache").into();
    made.paths[3] = dotted.clone().into();
    // A stand-in reached through a link of another depth marks no run.
    made.tool("jdk/bin/java", "#!/bin/sh\necho 21\n");
    let record = made.record();
    let [_, node, dist, modules] = trees();
    let jdk = tree(&[("bin/java", "#!/bin/sh\necho 21\n"), ("release", "21\n")]);
    for (tool, digest) in [
        ("java", jdk),
        ("node", node),
        ("apalache", dist),
        ("quint", modules),
    ] {
        assert_eq!(
            at(&record, &[tool, "install", "sha256"]),
            &text(&digest),
            "{tool}"
        );
    }
    let path = |path: &Path| text(path.to_str().expect("a UTF-8 path"));
    for (tool, given) in [
        ("java", made.at("java")),
        ("node", made.at("node-link/bin/node")),
        ("apalache", made.at("dist")),
        ("quint", dotted),
    ] {
        assert_eq!(at(&record, &[tool, "path"]), &path(&given), "{tool}");
    }
    made.paths[2] = made.at("absent").into();
    let none = text(&hexdigest(b""));
    assert_eq!(
        at(&made.record(), &["apalache", "install", "sha256"]),
        &none
    );
    made.paths[3] = "/quint".into();
    let refusal = made.refusal();
    let shallow = "index: /quint has fewer than two parents";
    assert!(refusal.starts_with(shallow), "{refusal}");
    // A relative path stands below the working directory, whose parents count as its own, so the
    // identity goes on to the first tool.
    made.paths[0] = made.at("absent").into();
    made.paths[3] = "quint".into();
    assert_eq!(made.refusal(), format!("os: {:?}", Some(libc::ENOENT)));
}

#[test]
fn a_tree_that_cannot_be_digested_ends_the_identity_behind_its_tool() {
    let made = made();
    let name = made.at("jdk").join(OsStr::from_bytes(b"raw\xff"));
    fs::write(&name, "").expect("the file is written");
    assert!(made.refusal().starts_with("value: "));
    fs::remove_file(&name).expect("the file leaves");
    assert_eq!(made.ran(), "java");
    if real_uid() != 0 {
        let release = made.at("jdk/release");
        fs::set_permissions(release, fs::Permissions::from_mode(0o0)).expect("the mode is set");
        assert_eq!(made.refusal(), format!("os: {:?}", Some(libc::EACCES)));
    }
    assert!(made.wrote_nothing());
}

#[test]
fn a_failed_listing_ends_the_identity_behind_the_tools() {
    let mut made = made();
    made.listing = || Err(tool_failure("the listing's own refusal".to_owned()));
    assert_eq!(made.refusal(), "refused: the listing's own refusal");
    assert_eq!(made.ran(), "java node quint");
    made.listing = || Err(Error::Os(io::Error::from_raw_os_error(libc::ENOENT)));
    assert_eq!(made.refusal(), format!("os: {:?}", Some(libc::ENOENT)));
    assert!(made.wrote_nothing());
}

/// The evidence directory is made with its parents, and an identity taken again replaces both files.
/// A destination that the writer refuses stays as it stood, `identity.json` ahead of `pins.txt`.
#[test]
fn the_evidence_files_are_made_or_replaced_and_a_refused_one_stays() {
    let mut made = made();
    made.paths[4] = made.at("a/b//./evidence").into();
    made.ended(None).expect("the identity is written");
    assert!(made.at("a/b/evidence/pins.txt").is_file());
    made.paths[4] = made.at("evidence").into();
    let (first, pins) = (made.record(), made.text("pins.txt"));
    for name in ["identity.json", "pins.txt", "other"] {
        fs::write(made.at("evidence").join(name), "old\n").expect("the file is written");
    }
    assert_eq!(made.record(), first);
    assert_eq!(
        (made.text("pins.txt"), made.text("other")),
        (pins, "old\n".to_owned())
    );

    let refused = |name: &str| {
        format!(
            "refused: --output '{{top}}/evidence/{name}' names an existing entry that is not a \
             regular file"
        )
    };
    fs::write(made.at("evidence/identity.json"), "old\n").expect("the file is written");
    fs::remove_file(made.at("evidence/pins.txt")).expect("the file leaves");
    symlink("other", made.at("evidence/pins.txt")).expect("the link is made");
    assert_eq!(made.refusal(), refused("pins.txt"));
    assert_ne!(made.text("identity.json"), "old\n");
    assert_eq!(made.text("other"), "old\n");
    fs::remove_file(made.at("evidence/identity.json")).expect("the file leaves");
    fs::create_dir(made.at("evidence/identity.json")).expect("the directory is made");
    assert_eq!(made.refusal(), refused("identity.json"));

    fs::rename(made.at("evidence"), made.at("moved")).expect("the directory moves");
    symlink("moved", made.at("evidence")).expect("the link is made");
    let lies = "refused: --output '{top}/evidence/identity.json' lies in '{top}/evidence', a \
                symbolic link";
    assert_eq!(made.refusal(), lies);
    made.paths[4] = made.at("top/verification/quint/expected.json").into();
    assert_eq!(made.refusal(), format!("os: {:?}", Some(libc::EEXIST)));
}

/// A shard's `output` is `quint` below the evidence directory with its links resolved, which a run
/// without a shard leaves unread. Every run reads the registry, by which its pin lines name the
/// architecture of the trees.
#[test]
fn a_shard_whose_output_or_registry_cannot_be_read_is_an_error() {
    let mut made = made();
    fs::create_dir(made.at("evidence")).expect("the directory is made");
    symlink("quint", made.at("evidence/quint")).expect("the link is made");
    made.ended(None).expect("a run without a shard passes");
    made.shard = Some((1, GITHUB));
    let refusal = made.refusal();
    assert!(refusal.starts_with("loop: "), "{refusal}");
    fs::remove_file(made.at("evidence/quint")).expect("the link leaves");
    let registry = made.at("top/verification/quint/expected.json");
    fs::rename(&registry, made.at("moved")).expect("the registry moves");
    let absent = "refused: unreadable {top}/top/verification/quint/expected.json: No such file or directory (os error 2)";
    for shard in [None, Some((1, GITHUB)), Some((1, HOSTED))] {
        made.shard = shard;
        assert_eq!(made.refusal(), absent);
    }
    symlink(made.at("moved"), registry).expect("the link is made");
    let linked = "refused: unreadable {top}/top/verification/quint/expected.json: verification/quint/expected.json is a symbolic link";
    assert_eq!(made.refusal(), linked);
}

#[test]
fn a_nul_in_a_path_is_a_value_error() {
    for at in [0, 1, 2, 3, 4] {
        let mut made = made();
        made.paths[at].push("\0x");
        assert_eq!(made.refusal(), "value: embedded null byte", "{at}");
    }
}

/// A path outside UTF-8 stands in `identity.json` with its bytes escaped, and the pin lines, which
/// cannot hold it, stay unwritten.
#[test]
fn a_path_outside_utf8_is_recorded_escaped_and_ends_the_pin_lines() {
    let mut made = made();
    let raw = made.scratch.0.join(OsStr::from_bytes(b"raw\xff"));
    fs::rename(made.at("node"), &raw).expect("the tree moves");
    made.paths[1] = raw.join("bin/node").into();
    let refusal = made.refusal();
    let sentence = "value: the pin lines hold a lone surrogate, which UTF-8 cannot encode";
    assert_eq!(refusal, sentence);
    assert!(made.text("identity.json").contains(r"raw\udcff/bin/node"));
    assert!(!made.at("evidence/pins.txt").exists());
}

/// The kernel keeps an ended child in this list until its parent reaps it.
fn children_of_this_thread() -> String {
    fs::read_to_string("/proc/thread-self/children").expect("the thread's children are listed")
}

#[test]
fn a_tool_past_the_bound_is_ended_and_reaped_and_nothing_is_written() {
    let made = made();
    made.tool("jdk/bin/java", "#!/bin/sh\nexec sleep 30\n");
    let mut control = std::process::Command::new(&made.paths[0])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .expect("the stand-in starts");
    let listed = format!("{} ", control.id());
    assert_eq!(children_of_this_thread(), listed, "a child that runs");
    control.kill().expect("the stand-in is ended");
    let limit = Duration::from_secs(60);
    let ended = process::leader_left_within(control.id(), limit, process::POLL, &|| false);
    assert_eq!(ended.expect("the child's state reads"), Leader::Exited);
    assert_eq!(children_of_this_thread(), listed, "an ended child");
    control.wait().expect("the stand-in is reaped");

    let error = made
        .ended(Some(Duration::from_secs(1)))
        .expect_err("the bound ends the tool");
    let sentence = "refused: {top}/jdk/bin/java -version ran past the bound of 1s";
    assert_eq!(made.worded(&error), sentence);
    assert_eq!(children_of_this_thread(), "", "no child is left");
    assert_eq!(made.ran(), "");
    assert!(made.wrote_nothing());
}
