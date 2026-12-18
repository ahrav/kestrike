//! The configuration check holds the committed files to the LSE build the module tree's guard
//! enforces: the Cargo config file is the one `target` table the GenMC judge admits and the one
//! tracked Cargo config entry, the module tree opens with the guard, the crate manifest selects the
//! roots and build script this check reads, each root opens with the include of the module tree, and
//! the build script leaves every exemption cfg unset. A unit-test root alone may hold one
//! crate-level `cfg` ahead of its include, [`NOT_CLIPPY`], which leaves it an empty crate under
//! Clippy. [`configuration_faults`] returns one sentence for each departure, in that order.

use std::ffi::OsStr;
use std::fs;
use std::ops::Range;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use toml::de::{DeTable, DeValue};

use crate::classes::{SPACE, compiled, compiled_bytes, is_word};
use crate::genmc::evidence::check_config;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::rust_text::{code_text, lexemes, masked_literals, source_text};
use crate::text::{Text, is_space, newlines, strip_str};

const EXEMPTIONS: [&str; 4] = ["miri", "kani", "loom", "protocol_contract"];

/// The guard's attribute with every whitespace run removed.
const GUARD: &str = "#[cfg(all(target_arch=\"aarch64\",not(target_feature=\"lse\"),not(any(miri,kani,loom,protocol_contract))))]";

/// The roots of `crates/kestrike/src` that compile the module tree, in the order of their faults.
const ROOTS: [&str; 5] = [
    "lib.rs",
    "worker.rs",
    "net_unit.rs",
    "failover_unit.rs",
    "storage_unit.rs",
];

/// The unit-test roots, each of which may hold [`NOT_CLIPPY`] ahead of its include. Under Clippy
/// such a root is an empty crate: a check emits no machine code for the guard to refuse, and the
/// same Cargo run checks the library's targets, which hold the guard, under the same flags.
const UNIT_ROOTS: [&str; 3] = ["net_unit.rs", "failover_unit.rs", "storage_unit.rs"];

/// The one crate-level `cfg` a root of [`UNIT_ROOTS`] may hold, with every whitespace run removed.
const NOT_CLIPPY: &str = "#![cfg(not(clippy))]";

/// The guard item: its attribute, then one call of the builtin through its absolute path, which no
/// `use` import or macro named `compile_error` can rebind, holding one cooked string literal and at
/// most a trailing comma.
static GUARD_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"(?ms)^(#\[cfg\([^\]]*\)\]){SPACE}*\n::core::compile_error!\({SPACE}*("(?:[^"\\]|\\.)*"){SPACE}*,?{SPACE}*\);"#
    ))
});

static INCLUDE_TREE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r#"(?m)^::core::include!\("mod\.rs"\);[ \t]*$"#));

/// A string continuation, a backslash before a newline and the whitespace behind it, which rustc
/// drops from a cooked literal. An escaped backslash matches first, so it starts no continuation.
static CONTINUATION: LazyLock<Regex> = LazyLock::new(|| compiled(r"\\(\\|\n[ \t\r\n]*)"));

/// A Cargo config file at any depth, the legacy name included, and a `.cargo` entry itself, which
/// Git tracks only as a file or a symlink.
static CARGO_CONFIG: LazyLock<regex::bytes::Regex> =
    LazyLock::new(|| compiled_bytes(r"(?-u)(?:^|/)\.cargo(?:/config(?:\.toml)?)?\z"));

/// The texts the check reads: `.cargo/config.toml`, and under `crates/kestrike/` the manifest, the
/// module tree `src/mod.rs`, each root of [`ROOTS`] and `build.rs`, with the tracked Cargo config
/// entries.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Inputs {
    config: String,
    manifest: String,
    tree: String,
    roots: Vec<(&'static str, String)>,
    build: String,
    configs: Vec<Text>,
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `first_item` holds where the item at byte `start` of `code` is the first item of `masked`, the
/// [`masked_literals`] view of `code`: only inner attributes whose text holds no `cfg`, followed by
/// white space and an opening parenthesis, stand ahead of it, so no earlier item, outer attribute,
/// macro or crate-level `cfg` disables or wraps it. An inner attribute that is `admitted` with its
/// white space removed stands ahead of it as well. `first_item` counts the code points of
/// `code[..start]` and cuts `masked` behind that many code points.
fn first_item(masked: &str, code: &str, start: usize, admitted: Option<&str>) -> bool {
    let points = code[..start].chars().count();
    let end = masked
        .char_indices()
        .nth(points)
        .map_or(masked.len(), |(at, _)| at);
    let mut prefix = strip_str(&masked[..end]);
    while let Some(rest) = prefix.strip_prefix("#![") {
        let mut depth = 0i64;
        let mut close = None;
        for (at, char) in prefix.char_indices() {
            depth += match char {
                '[' => 1,
                ']' => -1,
                _ => 0,
            };
            if char == ']' && depth == 0 {
                close = Some(at);
                break;
            }
        }
        let Some(close) = close else {
            return false;
        };
        if has_cfg(&rest[..close - 3])
            && admitted.is_none_or(|admitted| unspaced(&prefix[..=close]) != admitted)
        {
            return false;
        }
        prefix = strip_str(&prefix[close + 1..]);
    }
    prefix.is_empty()
}

/// `unspaced` returns `text` without its white space.
fn unspaced(text: &str) -> String {
    text.chars().filter(|c| !is_space(u32::from(*c))).collect()
}

fn has_cfg(text: &str) -> bool {
    text.match_indices("cfg").any(|(at, _)| {
        text[..at].chars().next_back().is_none_or(|c| !is_word(c))
            && text[at + 3..]
                .trim_start_matches(|c: char| {
                    is_space(u32::from(c)) || c == '\u{200e}' || c == '\u{200f}'
                })
                .starts_with('(')
    })
}

/// `outside_literals` returns `code[span]` with white space removed outside the comments, string
/// literals and char literals of `code`.
fn outside_literals(code: &str, span: Range<usize>) -> String {
    let literals: Vec<(usize, usize)> = lexemes(code)
        .into_iter()
        .filter(|&(_, start, stop)| start < span.end && stop > span.start)
        .map(|(_, start, stop)| (start, stop))
        .collect();
    code[span.clone()]
        .char_indices()
        .filter(|&(offset, c)| {
            let at = span.start + offset;
            !is_space(u32::from(c))
                || literals
                    .iter()
                    .any(|&(start, stop)| start <= at && at < stop)
        })
        .map(|(_, c)| c)
        .collect()
}

fn named(message: &str, name: &str, before: Option<fn(char) -> bool>) -> bool {
    let ahead = before.unwrap_or(is_word);
    message.match_indices(name).any(|(at, _)| {
        message[..at].chars().next_back().is_none_or(|c| !ahead(c))
            && message[at + name.len()..]
                .chars()
                .next()
                .is_none_or(|c| !is_word(c))
    })
}

fn capital_or_underscore(c: char) -> bool {
    c.is_ascii_uppercase() || c == '_'
}

/// `names_every_flag` holds where the guard's message, with its continuations folded, spells the
/// flag `-C target-feature=+lse` and each of the four variables that replace the config file's flags.
fn names_every_flag(literal: &str) -> bool {
    let message = CONTINUATION.replace_all(literal, |found: &regex::Captures<'_>| {
        if &found[1] == "\\" {
            found[0].to_owned()
        } else {
            String::new()
        }
    });
    message.contains("-C target-feature=+lse")
        && named(&message, "RUSTFLAGS", Some(capital_or_underscore))
        && named(&message, "CARGO_ENCODED_RUSTFLAGS", None)
        && named(&message, "RUSTDOCFLAGS", Some(capital_or_underscore))
        && named(&message, "CARGO_ENCODED_RUSTDOCFLAGS", None)
}

fn sets_exemption(code: &str) -> bool {
    code.match_indices("rustc-cfg=").any(|(at, found)| {
        let rest = &code[at + found.len()..];
        EXEMPTIONS.iter().any(|name| {
            rest.strip_prefix(name)
                .is_some_and(|behind| behind.chars().next().is_none_or(|c| !is_word(c)))
        })
    })
}

/// `cargo_configs` gives the tracked Cargo config entries of `listing`, the NUL-separated names of
/// `git ls-files -z`, each decoded as Python's `surrogateescape` decodes bytes outside UTF-8.
fn cargo_configs(listing: &[u8]) -> Vec<Text> {
    listing
        .split(|byte| *byte == 0)
        .filter(|name| CARGO_CONFIG.is_match(name))
        .map(|name| Text::from_os(OsStr::from_bytes(name)))
        .collect()
}

/// `value` converts TOML strings, arrays and tables to JSON. A value of another kind at any depth
/// makes `value` return `None`.
fn value(toml: &DeValue<'_>) -> Option<Value> {
    Some(match toml {
        DeValue::String(text) => Value::String(Text::from(text.as_ref())),
        DeValue::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| value(item.get_ref()))
                .collect::<Option<_>>()?,
        ),
        DeValue::Table(table) => Value::Object(object(table)?),
        _ => return None,
    })
}

fn object(table: &DeTable<'_>) -> Option<Object> {
    let mut members = Object::new();
    for (key, item) in table.iter() {
        members.insert(key.get_ref().as_ref(), value(item.get_ref())?);
    }
    Some(members)
}

/// `admitted` holds where `config` parses to one `target` table that the GenMC judge's
/// [`check_config`] accepts as its one valid `target` table.
fn admitted(config: &str) -> bool {
    let parsed = DeTable::parse(config).expect("the config file parses as TOML");
    let Some(members) = object(parsed.get_ref()) else {
        return false;
    };
    if members
        .iter()
        .map(|(key, _)| key.to_string())
        .collect::<Vec<_>>()
        != ["target"]
    {
        return false;
    }
    let scratch = Scratch::new("kani-configuration");
    fs::write(
        scratch.0.join("cargo-config.json"),
        json::line(&Value::Object(members)),
    )
    .expect("the configuration is written");
    check_config(&scratch.0).is_ok()
}

fn member<'t, 'i>(table: &'t DeTable<'i>, key: &str) -> Option<&'t DeValue<'i>> {
    table.get(key).map(|item| item.get_ref())
}

fn table<'t, 'i>(value: &'t DeValue<'i>, what: &str) -> &'t DeTable<'i> {
    match value {
        DeValue::Table(table) => table,
        _ => panic!("the manifest's {what} is no table"),
    }
}

fn is_text(value: Option<&DeValue<'_>>, text: &str) -> bool {
    matches!(value, Some(DeValue::String(found)) if found == text)
}

/// `configuration_faults` returns the departures of `inputs` from the LSE build, in the order the
/// module comment gives.
fn configuration_faults(inputs: &Inputs) -> Vec<String> {
    let mut faults = Vec::new();
    if !admitted(&inputs.config) {
        faults.push("the config file is not the admitted target table".to_owned());
    }
    if inputs.configs != [Text::from(".cargo/config.toml")] {
        let mut sorted = inputs.configs.clone();
        sorted.sort();
        faults.push(format!(
            "the repository holds Cargo config files {}",
            listed(sorted.iter())
        ));
    }
    let code =
        code_text(&inputs.tree, Path::new("mod.rs")).expect("the module tree's comments close");
    let masked = masked_literals(&code);
    let guard = GUARD_ITEM.captures_iter(&code).find(|found| {
        let item = found.get(0).expect("the match");
        let attribute = found.get(1).expect("the attribute");
        outside_literals(&code, attribute.range()) == GUARD
            && first_item(&masked, &code, item.start(), None)
    });
    match guard {
        None => faults.push("the module tree does not open with the guard".to_owned()),
        Some(found) if !names_every_flag(&found[2]) => {
            faults.push("the guard's message omits the flag or a variable".to_owned());
        }
        Some(_) => {}
    }
    faults.extend(manifest_faults(&inputs.manifest));
    for (name, text) in &inputs.roots {
        let code = code_text(text, Path::new(name)).expect("the root's comments close");
        let masked = masked_literals(&code);
        let admitted = UNIT_ROOTS.contains(name).then_some(NOT_CLIPPY);
        if !INCLUDE_TREE
            .find_iter(&code)
            .any(|found| first_item(&masked, &code, found.start(), admitted))
        {
            faults.push(format!(
                "{name} does not open with the include of the module tree"
            ));
        }
    }
    let build =
        code_text(&inputs.build, Path::new("build.rs")).expect("the build script's comments close");
    if sets_exemption(&build) {
        faults.push("the build script sets an exemption cfg".to_owned());
    }
    faults
}

/// `listed` writes `names` as Python writes a list of texts.
fn listed<'t>(names: impl Iterator<Item = &'t Text>) -> String {
    format!("[{}]", names.map(Text::repr).collect::<Vec<_>>().join(", "))
}

/// `manifest_faults` reads the crate manifest `manifest`: the library root, the roots of the three
/// unit-test targets, every `[[test]]` target whose root is a file of `src`, and the build script,
/// which `build = true` selects as `build.rs` and `build = false` turns off.
fn manifest_faults(manifest: &str) -> Vec<String> {
    let parsed = DeTable::parse(manifest).expect("the manifest parses as TOML");
    let document = parsed.get_ref();
    let package = table(
        member(document, "package").expect("the manifest has a package"),
        "package",
    );
    let mut faults = Vec::new();
    let library = match member(document, "lib") {
        None => true,
        Some(lib) => {
            member(table(lib, "lib"), "path").is_none_or(|path| is_text(Some(path), "src/lib.rs"))
        }
    };
    if !library || matches!(member(package, "autolib"), Some(DeValue::Boolean(false))) {
        faults.push("the manifest does not select src/lib.rs as the library root".to_owned());
    }
    let targets: Vec<&DeTable<'_>> = match member(document, "test") {
        None => Vec::new(),
        Some(DeValue::Array(items)) => items
            .iter()
            .map(|item| table(item.get_ref(), "test target"))
            .collect(),
        Some(_) => panic!("the manifest's test targets are no array"),
    };
    for (name, root) in [
        ("sim_worker", "src/worker.rs"),
        ("net_unit", "src/net_unit.rs"),
        ("failover_unit", "src/failover_unit.rs"),
        ("storage_unit", "src/storage_unit.rs"),
    ] {
        let paths: Vec<Option<&DeValue<'_>>> = targets
            .iter()
            .filter(|target| is_text(member(target, "name"), name))
            .map(|target| member(target, "path"))
            .collect();
        if !(paths.len() == 1 && is_text(paths[0], root)) {
            faults.push(format!(
                "the manifest does not select {root} as the {name} root"
            ));
        }
    }
    let mut unread: Vec<Text> = targets
        .iter()
        .map(|target| match member(target, "path") {
            None => String::new(),
            Some(DeValue::String(path)) => path.to_string(),
            Some(_) => panic!("a test target's path is no string"),
        })
        .filter(|path| {
            path.strip_prefix("src/")
                .is_some_and(|file| !ROOTS.contains(&file))
        })
        .map(|path| Text::from(path.as_str()))
        .collect();
    unread.sort();
    if !unread.is_empty() {
        faults.push(format!(
            "the manifest's test targets {} compile the module tree from roots this check does not read",
            listed(unread.iter())
        ));
    }
    match member(package, "build") {
        None | Some(DeValue::Boolean(_)) => {}
        Some(script) if is_text(Some(script), "build.rs") => {}
        Some(_) => {
            faults.push("the manifest does not select build.rs as the build script".to_owned())
        }
    }
    faults
}

/// `listing` is the output of `git ls-files -z` at the checkout's top, run with every `GIT_`
/// variable of this process removed and within 120 seconds.
fn listing() -> Vec<u8> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(checkout())
        .args(["ls-files", "-z"])
        .stdin(Stdio::null());
    for (name, _) in std::env::vars_os() {
        if name.as_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
    let output = crate::restart::bounded(command, Duration::from_secs(120));
    assert!(
        output.status.success(),
        "git ls-files exits {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn read(path: &str) -> String {
    source_text(&checkout().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// `committed` reads the inputs from the checkout: the config file and the manifest with every
/// `\r\n` and lone `\r` read as `\n`, the Rust sources with each `\r\n` read as `\n` and a lone `\r`
/// kept, as rustc reads them.
fn committed() -> (Inputs, Vec<u8>) {
    let text = |path: &str| {
        newlines(
            fs::read_to_string(checkout().join(path))
                .unwrap_or_else(|error| panic!("{path}: {error}")),
        )
    };
    let listing = listing();
    let inputs = Inputs {
        config: text(".cargo/config.toml"),
        manifest: text("crates/kestrike/Cargo.toml"),
        tree: read("crates/kestrike/src/mod.rs"),
        roots: ROOTS
            .iter()
            .map(|name| (*name, read(&format!("crates/kestrike/src/{name}"))))
            .collect(),
        build: read("crates/kestrike/build.rs"),
        configs: cargo_configs(&listing),
    };
    (inputs, listing)
}

#[test]
fn the_committed_configuration_is_admitted_and_guarded() {
    let (inputs, _) = committed();
    assert_eq!(configuration_faults(&inputs), Vec::<String>::new());
}

struct Planted {
    base: Inputs,
    listing: Vec<u8>,
    item: String,
}

const INCLUDE: &str = "::core::include!(\"mod.rs\");";

impl Planted {
    fn new() -> Self {
        let (base, listing) = committed();
        let item = GUARD_ITEM
            .find(&base.tree)
            .expect("the committed tree holds the guard")
            .as_str()
            .to_owned();
        Self {
            base,
            listing,
            item,
        }
    }

    fn with(&self, change: impl FnOnce(&mut Inputs)) -> Inputs {
        let mut inputs = self.base.clone();
        change(&mut inputs);
        assert_ne!(
            inputs, self.base,
            "the planted change leaves the inputs as they stand"
        );
        inputs
    }

    fn config(&self, old: &str, new: &str) -> Inputs {
        self.with(|inputs| inputs.config = inputs.config.replacen(old, new, 1))
    }

    fn manifest(&self, old: &str, new: &str) -> Inputs {
        self.with(|inputs| inputs.manifest = inputs.manifest.replacen(old, new, 1))
    }

    fn tree(&self, old: &str, new: &str) -> Inputs {
        self.with(|inputs| inputs.tree = inputs.tree.replacen(old, new, 1))
    }

    fn item(&self, new: &str) -> Inputs {
        let new = new.replace("ITEM", &self.item);
        self.with(|inputs| inputs.tree = inputs.tree.replace(&self.item, &new))
    }

    fn root(&self, name: &str, new: &str, old: &str) -> Inputs {
        self.with(|inputs| {
            let (_, text) = inputs
                .roots
                .iter_mut()
                .find(|(root, _)| *root == name)
                .expect("a root of ROOTS");
            *text = text.replacen(old, new, 1);
        })
    }

    fn include(&self, name: &str, new: &str) -> Inputs {
        self.root(name, &new.replace("INCLUDE", INCLUDE), INCLUDE)
    }

    fn build(&self, added: &str) -> Inputs {
        self.with(|inputs| inputs.build.push_str(added))
    }

    fn listed(&self, added: &[u8]) -> Inputs {
        let listing = [self.listing.as_slice(), added].concat();
        self.with(|inputs| inputs.configs = cargo_configs(&listing))
    }

    /// `read_back` writes `tree` to a scratch file and reads it as the committed tree is read, so a
    /// lone `\r` stays in the text.
    fn read_back(&self, tree: &str) -> Inputs {
        let scratch = Scratch::new("kani-configuration");
        let path = scratch.0.join("mod.rs");
        fs::write(&path, tree).expect("the planted tree is written");
        let tree = source_text(&path).expect("the planted tree reads");
        self.with(|inputs| inputs.tree = tree)
    }
}

const GUARDS: &str = "the module tree does not open with the guard";
const MESSAGE: &str = "the guard's message omits the flag or a variable";
const CONFIG: &str = "the config file is not the admitted target table";
const BUILD: &str = "the manifest does not select build.rs as the build script";
const LIBRARY: &str = "the manifest does not select src/lib.rs as the library root";
const WORKER: &str = "the manifest does not select src/worker.rs as the sim_worker root";
const EXEMPTION: &str = "the build script sets an exemption cfg";

fn unopened(name: &str) -> String {
    format!("{name} does not open with the include of the module tree")
}

#[test]
fn each_planted_fault_gives_its_sentence_and_each_admitted_change_gives_none() {
    let planted = Planted::new();
    let manifest = |old: &str, new: &str| planted.manifest(old, new);
    let message = |old: &str, new: &str| (planted.tree(old, new), MESSAGE.to_owned());
    let crlf = planted.base.tree.replacen(
        &format!("\n{}", planted.item),
        &format!("\r{}", planted.item.replace('\n', "\r")),
        1,
    );
    let mut faults: Vec<(&str, Inputs, String)> = vec![
        ("a changed flag", planted.config("\"target-feature=+lse\"", "\"target-feature=+rcpc\""), CONFIG.to_owned()),
        ("an added flag", planted.config("\"target-feature=+lse\"]", "\"target-feature=+lse\", \"-C\", \"opt-level=3\"]"), CONFIG.to_owned()),
        ("a redirected library root", manifest("[[test]]", "[lib]\npath = \"src/other.rs\"\n\n[[test]]"), LIBRARY.to_owned()),
        ("a disabled library autodiscovery", manifest("publish = false", "publish = false\nautolib = false"), LIBRARY.to_owned()),
        ("a redirected worker root", manifest("path = \"src/worker.rs\"", "path = \"tests/sim_worker.rs\""), WORKER.to_owned()),
        ("a worker target without its path", manifest("path = \"src/worker.rs\"\n", ""), WORKER.to_owned()),
        ("a renamed worker target", manifest("name = \"sim_worker\"", "name = \"other_worker\""), WORKER.to_owned()),
        ("a redirected net_unit root", manifest("path = \"src/net_unit.rs\"", "path = \"tests/net_unit.rs\""), "the manifest does not select src/net_unit.rs as the net_unit root".to_owned()),
        ("a redirected failover_unit root", manifest("path = \"src/failover_unit.rs\"", "path = \"tests/failover_unit.rs\""), "the manifest does not select src/failover_unit.rs as the failover_unit root".to_owned()),
        ("the unit-test attribute ahead of the include of failover_unit", planted.include("failover_unit.rs", "#[macro_use]\nextern crate unit_test_attribute;\n\nINCLUDE"), unopened("failover_unit.rs")),
        ("a redirected storage_unit root", manifest("path = \"src/storage_unit.rs\"", "path = \"tests/storage_unit.rs\""), "the manifest does not select src/storage_unit.rs as the storage_unit root".to_owned()),
        ("a fifth test target of the module tree", planted.with(|inputs| inputs.manifest.push_str("\n[[test]]\nname = \"index_unit\"\npath = \"src/index_unit.rs\"\n")), "the manifest's test targets ['src/index_unit.rs'] compile the module tree from roots this check does not read".to_owned()),
        ("the unit-test attribute ahead of the include", planted.include("net_unit.rs", "#[macro_use]\nextern crate unit_test_attribute;\n\nINCLUDE"), unopened("net_unit.rs")),
        ("a root macro ahead of the include", planted.include("lib.rs", "#[cfg(test)]\nmacro_rules! library_unit_test {\n    ($($test:tt)*) => {};\n}\n\nINCLUDE"), unopened("lib.rs")),
        ("a redirected build script", manifest("publish = false", "publish = false\nbuild = \"other.rs\""), BUILD.to_owned()),
        ("a list of build scripts", manifest("publish = false", "publish = false\nbuild = [\"build.rs\", \"other.rs\"]"), BUILD.to_owned()),
        ("a removed guard", planted.item(""), GUARDS.to_owned()),
        ("a guard inside a comment", planted.item("/*\nITEM\n*/"), GUARDS.to_owned()),
        ("a guard joined to a line comment by lone CRs", planted.read_back(&crlf), GUARDS.to_owned()),
        ("a guard inside a module", planted.item("mod guarded {\nITEM\n}"), GUARDS.to_owned()),
        ("a stacked cfg attribute", planted.item("#[cfg(test)]\nITEM"), GUARDS.to_owned()),
        ("a fifth exemption", planted.tree("protocol_contract))", "protocol_contract, test))"), GUARDS.to_owned()),
        ("an added conjunct", planted.tree("not(target_feature = \"lse\"),", "not(target_feature = \"lse\"),\n    target_os = \"linux\","), GUARDS.to_owned()),
        ("a bare compile_error call", planted.tree("::core::compile_error!(", "compile_error!("), GUARDS.to_owned()),
        ("a call holding more than the message", planted.tree("ancestors.\"\n);", "ancestors.\".to_owned()\n);"), GUARDS.to_owned()),
        ("a second message argument", planted.tree("ancestors.\"\n);", "ancestors.\", \"more\"\n);"), GUARDS.to_owned()),
    ];
    faults.extend(
        [
            (
                "a message without the flag",
                message("pass `-C target-feature=+lse`", "pass the feature"),
            ),
            (
                "a message without RUSTFLAGS",
                message(
                    "RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS",
                    "CARGO_ENCODED_RUSTFLAGS",
                ),
            ),
            (
                "a message without CARGO_ENCODED_RUSTFLAGS",
                message("RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS,", "RUSTFLAGS,"),
            ),
            (
                "a message without RUSTDOCFLAGS",
                message(
                    "RUSTDOCFLAGS and CARGO_ENCODED_RUSTDOCFLAGS",
                    "CARGO_ENCODED_RUSTDOCFLAGS",
                ),
            ),
            (
                "a message without CARGO_ENCODED_RUSTDOCFLAGS",
                message(
                    "RUSTDOCFLAGS and CARGO_ENCODED_RUSTDOCFLAGS for",
                    "RUSTDOCFLAGS for",
                ),
            ),
            (
                "a message whose flag holds an escaped backslash before a newline",
                message(
                    "pass `-C target-feature=+lse`",
                    "pass `-C target-\\\\\n     feature=+lse`",
                ),
            ),
        ]
        .map(|(name, (inputs, fault))| (name, inputs, fault)),
    );
    faults.extend([
        ("a spaced architecture name", planted.tree("target_arch = \"aarch64\"", "target_arch = \"aarch 64\""), GUARDS.to_owned()),
        ("a spaced feature name", planted.tree("target_feature = \"lse\"", "target_feature = \"l se\""), GUARDS.to_owned()),
        ("a root without the include", planted.include("worker.rs", ""), unopened("worker.rs")),
        ("a bare include", planted.include("lib.rs", "include!(\"mod.rs\");"), unopened("lib.rs")),
        ("a commented include", planted.include("lib.rs", "// INCLUDE"), unopened("lib.rs")),
        ("a root including the tree inside a module", planted.include("lib.rs", "mod nested {\nINCLUDE\n}"), unopened("lib.rs")),
        ("an include under a cfg", planted.include("worker.rs", "#[cfg(any())]\nINCLUDE"), unopened("worker.rs")),
        ("a macro definition before the guard", planted.item("macro_rules! compile_error { ($($t:tt)*) => {}; }\nITEM"), GUARDS.to_owned()),
        ("a guard inside a discarding macro", planted.item("discard!(\n;\nITEM\n);"), GUARDS.to_owned()),
        ("an include inside a discarding macro", planted.include("lib.rs", "discard!(\n;\nINCLUDE\n);"), unopened("lib.rs")),
        ("a crate-level cfg on a root", planted.root("lib.rs", "#![cfg(not(target_arch = \"aarch64\"))]\n#![cfg_attr(", "#![cfg_attr("), unopened("lib.rs")),
        ("a cfg_attr applying a crate-level cfg", planted.root("lib.rs", "#![cfg_attr(target_arch = \"aarch64\", cfg(any()))]\n#![cfg_attr(", "#![cfg_attr("), unopened("lib.rs")),
        ("the unit-test roots' crate-level cfg on the library's root", planted.root("lib.rs", "#![cfg(not(clippy))]\n#![cfg_attr(", "#![cfg_attr("), unopened("lib.rs")),
        ("the unit-test roots' crate-level cfg on the worker's root", planted.root("worker.rs", "#![cfg(not(clippy))]\n#![allow(", "#![allow("), unopened("worker.rs")),
        ("a unit-test root that is empty outside Clippy", planted.root("net_unit.rs", "#![cfg(clippy)]", NOT_CLIPPY), unopened("net_unit.rs")),
        ("a unit-test root's crate-level cfg with a second predicate", planted.root("storage_unit.rs", "#![cfg(not(any(clippy, test)))]", NOT_CLIPPY), unopened("storage_unit.rs")),
        ("a second crate-level cfg on a unit-test root", planted.root("failover_unit.rs", "#![cfg(not(clippy))]\n#![cfg(any())]", NOT_CLIPPY), unopened("failover_unit.rs")),
        ("a nested Cargo config file", planted.listed(b"crates/kestrike/.cargo/config.toml\0"), "the repository holds Cargo config files ['.cargo/config.toml', 'crates/kestrike/.cargo/config.toml']".to_owned()),
        ("a nested legacy Cargo config file", planted.listed(b"crates/kestrike/.cargo/config\0"), "the repository holds Cargo config files ['.cargo/config.toml', 'crates/kestrike/.cargo/config']".to_owned()),
    ]);
    for mark in ['\u{200e}', '\u{200f}'] {
        faults.push((
            if mark == '\u{200e}' {
                "a cfg_attr applying a cfg spaced by U+200E"
            } else {
                "a cfg_attr applying a cfg spaced by U+200F"
            },
            planted.root(
                "worker.rs",
                &format!("#![cfg_attr(target_arch = \"aarch64\", cfg{mark}(any()))]\n#![allow("),
                "#![allow(",
            ),
            unopened("worker.rs"),
        ));
    }
    for exemption in EXEMPTIONS {
        faults.push((
            exemption,
            planted.build(&format!(
                "\nfn more() {{ println!(\"cargo::rustc-cfg={exemption}\"); }}\n"
            )),
            EXEMPTION.to_owned(),
        ));
    }
    assert_eq!(faults.len(), 57);
    for (name, inputs, fault) in &faults {
        assert_eq!(configuration_faults(inputs), [fault.as_str()], "{name}");
    }

    let admitted: [(&str, Inputs); 14] = [
        (
            "a unit-test root without its crate-level cfg",
            planted.root("net_unit.rs", "", "#![cfg(not(clippy))]\n"),
        ),
        (
            "a unit-test root's crate-level cfg with white space",
            planted.root("failover_unit.rs", "#![ cfg( not( clippy ) ) ]", NOT_CLIPPY),
        ),
        (
            "a bracket inside a doc literal",
            planted.include("lib.rs", "#![doc = \"{ ]\"]\nINCLUDE"),
        ),
        (
            "a forbid lint before the include",
            planted.include("lib.rs", "#![forbid(unsafe_op_in_unsafe_fn)]\nINCLUDE"),
        ),
        (
            "a recursion limit before the include",
            planted.include("worker.rs", "#![recursion_limit = \"256\"]\nINCLUDE"),
        ),
        (
            "a recursion limit under cfg_attr before the include",
            planted.include(
                "worker.rs",
                "#![cfg_attr(all(), recursion_limit = \"256\")]\nINCLUDE",
            ),
        ),
        (
            "a line comment after the include",
            planted.include("worker.rs", "INCLUDE // the module tree"),
        ),
        (
            "an explicit library root of src/lib.rs",
            manifest("[[test]]", "[lib]\npath = \"src/lib.rs\"\n\n[[test]]"),
        ),
        (
            "an explicit build script of build.rs",
            manifest("publish = false", "publish = false\nbuild = \"build.rs\""),
        ),
        (
            "a build script selected by true",
            manifest("publish = false", "publish = false\nbuild = true"),
        ),
        (
            "a disabled build script",
            manifest("publish = false", "publish = false\nbuild = false"),
        ),
        (
            "a trailing comma after the message",
            planted.tree("ancestors.\"\n);", "ancestors.\",\n);"),
        ),
        (
            "a continuation inside the flag",
            planted.tree(
                "pass `-C target-feature=+lse`",
                "pass `-C target-\\\n     feature=+lse`",
            ),
        ),
        (
            "a build script comment naming an exemption",
            planted.build("\n// cargo::rustc-cfg=loom is never printed.\n"),
        ),
    ];
    for (name, inputs) in &admitted {
        assert_eq!(configuration_faults(inputs), Vec::<String>::new(), "{name}");
    }
}

#[test]
fn each_name_the_check_reads_holds_its_edges_on_both_sides() {
    let planted = Planted::new();
    let edges = ['a', 'A', '_', '1', '\u{e9}', '-'];
    let at = |spelled: &str, old: &str, edge: char, before: bool| {
        let new = if before {
            old.replacen(spelled, &format!("{edge}{spelled}"), 1)
        } else {
            old.replacen(spelled, &format!("{spelled}{edge}"), 1)
        };
        planted.tree(old, &new)
    };
    for (spelled, old, guarded_before) in [
        ("RUSTFLAGS", "RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS", "A_"),
        (
            "CARGO_ENCODED_RUSTFLAGS",
            "and CARGO_ENCODED_RUSTFLAGS,",
            "aA_1\u{e9}",
        ),
        ("RUSTDOCFLAGS", "or RUSTDOCFLAGS and", "A_"),
        (
            "CARGO_ENCODED_RUSTDOCFLAGS",
            "and CARGO_ENCODED_RUSTDOCFLAGS for",
            "aA_1\u{e9}",
        ),
    ] {
        for edge in edges {
            let before = if guarded_before.contains(edge) {
                vec![MESSAGE]
            } else {
                Vec::new()
            };
            assert_eq!(
                configuration_faults(&at(spelled, old, edge, true)),
                before,
                "{edge}{spelled}"
            );
            let after = if edge == '-' {
                Vec::new()
            } else {
                vec![MESSAGE]
            };
            assert_eq!(
                configuration_faults(&at(spelled, old, edge, false)),
                after,
                "{spelled}{edge}"
            );
        }
    }
    for edge in edges {
        let opened = |attribute: String| {
            configuration_faults(&planted.root(
                "worker.rs",
                &format!("{attribute}\n#![allow("),
                "#![allow(",
            ))
        };
        let before = opened(format!(
            "#![cfg_attr(target_arch = \"aarch64\", {edge}cfg(any()))]"
        ));
        let expected = if edge == '-' {
            vec![unopened("worker.rs")]
        } else {
            Vec::new()
        };
        assert_eq!(before, expected, "{edge}cfg");
        let after = opened(format!(
            "#![cfg_attr(target_arch = \"aarch64\", cfg{edge}(any()))]"
        ));
        assert_eq!(after, Vec::<String>::new(), "cfg{edge}");
        let set = configuration_faults(&planted.build(&format!(
            "\nfn more() {{ println!(\"cargo::rustc-cfg=loom{edge}\"); }}\n"
        )));
        let expected = if edge == '-' {
            vec![EXEMPTION]
        } else {
            Vec::new()
        };
        assert_eq!(set, expected, "loom{edge}");
    }
}

#[test]
fn the_cargo_config_census_reads_every_tracked_entry() {
    let listing = b".cargo/config.toml\0.cargo/mutants.toml\0crates/caf\xc3\xa9/.cargo/config.toml\0crates/x/.cargo/config\0tools/.cargo\0unrelated\xff.rs\0crates/\xff/.cargo/config.toml\0crates/y/.cargo/config.toml\n\0";
    let expected: Vec<Text> = [
        b".cargo/config.toml".as_slice(),
        b"crates/caf\xc3\xa9/.cargo/config.toml",
        b"crates/x/.cargo/config",
        b"tools/.cargo",
        b"crates/\xff/.cargo/config.toml",
    ]
    .map(|name| Text::from_os(OsStr::from_bytes(name)))
    .into();
    assert_eq!(cargo_configs(listing), expected);
    assert_eq!(
        listed(expected.iter()),
        "['.cargo/config.toml', 'crates/caf\u{e9}/.cargo/config.toml', 'crates/x/.cargo/config', 'tools/.cargo', 'crates/\\udcff/.cargo/config.toml']"
    );
}
