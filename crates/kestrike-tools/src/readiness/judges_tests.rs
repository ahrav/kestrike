use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, FileExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::*;
use crate::acceptance::context_support;
use crate::hit_gate::{Kind, read_open};
use crate::json::{Object, Value};
use crate::measurement_frame::edits_support::string;
use crate::measurement_frame::test_support::{items, members};
use crate::paths::tests::Scratch;
use crate::readiness::record_support::{self, CONTEXT, admitted_rows};
use crate::recovery_packages;

const ROWS: &str = include_str!("judges_recorded.json");
const RELEASE: &str = "3.9.25";
const SH: &str = "/bin/sh";
const HIT_GATE: &str = "hit-gate.py";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    let rows = admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}"));
    match members(rows.get("recorded").expect("the rows file holds recorded")).get("python") {
        Some(Value::String(release)) if *release == RELEASE => rows,
        other => panic!("the rows file names another python: {other:?}"),
    }
});

fn head(key: &str) -> &'static Value {
    members(
        RECORDED
            .get("recorded")
            .expect("the rows file holds recorded"),
    )
    .get(key)
    .unwrap_or_else(|| panic!("the rows file's head holds {key}"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(RECORDED.get("rows").expect("the rows file holds its rows"))
        .iter()
        .map(members)
}

fn plain(value: &Value) -> &str {
    string(value).to_str().expect("a recorded text is UTF-8")
}

fn field<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row {:?} holds {key}", row.get("name")))
}

fn name_of(row: &Object) -> &str {
    plain(field(row, "name"))
}

fn named(name: &str) -> &'static Object {
    rows()
        .find(|row| name_of(row) == name)
        .unwrap_or_else(|| panic!("a row is named {name}"))
}

fn of_case(case: &str) -> Vec<&'static Object> {
    let found: Vec<_> = rows()
        .filter(|row| plain(field(row, "case")) == case)
        .collect();
    assert!(!found.is_empty(), "the case {case} holds rows");
    found
}

fn texts<'a>(values: impl IntoIterator<Item = &'a str>) -> Value {
    Value::Array(
        values
            .into_iter()
            .map(|value| Value::String(Text::from(value)))
            .collect(),
    )
}

fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// `moved` is `value` with the recorder's scratch root replaced by `to` in every text and key, so a
/// sentence or a map that names a path of the recorder names the case's path.
fn moved(value: &Value, to: &Path) -> Value {
    shifted(value, string(head("root")), &Text::from_os(to.as_os_str()))
}

fn shifted(value: &Value, from: &Text, to: &Text) -> Value {
    match value {
        Value::String(value) => Value::String(value.replace(from, to)),
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| shifted(value, from, to))
                .collect(),
        ),
        Value::Object(members) => {
            let mut object = Object::new();
            for (key, value) in members.iter() {
                object.insert(key.replace(from, to), shifted(value, from, to));
            }
            Value::Object(object)
        }
        other => other.clone(),
    }
}

/// `committed` holds the parsed hardware manifest in `document` alone, its digest in the acceptance
/// context's `manifest_sha256`, the two members the hit gate's adapter reads, and the catalog with
/// the rows file's `added` record.
fn committed(root: &Path) -> Committed {
    let mut context = record_support::context(root.to_path_buf());
    for (id, record) in members(head("added")).iter() {
        context.catalog.insert(id.clone(), record.clone());
    }
    let manifest = context
        .files
        .iter()
        .find(|(key, _)| *key == "hardware_profiles_sha256")
        .and_then(|(_, data)| data.clone())
        .expect("the context holds the hardware manifest");
    let document = recovery_packages::parse(&manifest, &Text::from("hardware manifest"))
        .expect("the hardware manifest parses");
    let mut acceptance_ctx = context_support::context();
    acceptance_ctx.manifest_sha256 = python::hexdigest(&manifest);
    acceptance_ctx.document = Value::Null;
    Committed {
        context,
        acceptance_gates: Vec::new(),
        document,
        hit_gate_open: Vec::new(),
        quint_blocked: Value::Null,
        end_cases: Vec::new(),
        acceptance_ctx,
        log: Value::Null,
    }
}

fn unlaned(
    _: &Value,
    _: &Text,
    _: &Value,
    _: &[Value],
    _: &Text,
    _: &Text,
) -> Result<Vec<Text>, Text> {
    Err(Text::from("the hardware lane judges no run of these cases"))
}

const LANE: &Lane<'static> = &unlaned;

fn octal(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("\\{byte:03o}")).collect()
}

/// `stand_in` returns the `sh` script of the launcher the rerun starts. The launcher copies the
/// catalog and the profiles beside itself and records there the `--evidence=` value, the
/// `--fresh-build` path, whether a directory stands at that path while the launcher runs, the
/// variable `JUDGES_MARK`, each word that is no absolute path up to its `=`, each such word without
/// an `=` whole, and its last word. It then writes the recorded record at the path of `--record=`,
/// prints the recorded image line and exits 0.
fn stand_in() -> String {
    let record = octal(plain(head("record")).as_bytes());
    let image = octal(plain(head("image")).as_bytes());
    [
        "prior=",
        "for arg do",
        "  case $prior in --fresh-build) build=$arg ;; esac",
        "  prior=$arg",
        "  case $arg in",
        "    --record=*) record=${arg#--record=} ;;",
        "    --catalog=*) catalog=${arg#--catalog=} ;;",
        "    --profiles=*) profiles=${arg#--profiles=} ;;",
        "    --evidence=*) evidence=${arg#--evidence=} ;;",
        "  esac",
        "  case $arg in /*) ;; *) printf '%s\\n' \"${arg%%=*}\" >> \"$0.words\" ;; esac",
        "  case $arg in /*|*=*) ;; *) printf '%s\\n' \"$arg\" >> \"$0.bare\" ;; esac",
        "done",
        "printf '%s' \"$prior\" > \"$0.last\"",
        "if test -d \"$build\"; then standing=directory; else standing=absent; fi",
        "printf '%s' \"$standing\" > \"$0.standing\"",
        "/bin/cat \"$catalog\" > \"$0.catalog\"",
        "/bin/cat \"$profiles\" > \"$0.profiles\"",
        "printf '%s' \"$evidence\" > \"$0.evidence\"",
        "printf '%s' \"$build\" > \"$0.build\"",
        "printf '%s' \"$JUDGES_MARK\" > \"$0.mark\"",
        &format!("printf '{record}' > \"$record\""),
        &format!("printf '{image}'"),
        "exit 0",
    ]
    .join("\n")
        + "\n"
}

fn put(path: &Path, bytes: &[u8]) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{} is written: {error}", path.display()));
}

/// `folder` makes a directory of mode 0700 under any umask.
fn folder(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(0o700)))
        .unwrap_or_else(|error| panic!("{} is made: {error}", path.display()));
}

fn bytes_of_hex(value: &Value) -> Vec<u8> {
    let hex = plain(value).as_bytes();
    assert!(
        hex.len().is_multiple_of(2) && hex.iter().all(u8::is_ascii_hexdigit),
        "a recorded file's bytes are pairs of hexadecimal digits: {value:?}"
    );
    hex.chunks(2)
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).expect("hex is ASCII"), 16)
                .expect("a recorded byte is two hexadecimal digits")
        })
        .collect()
}

fn make(at: &Path, kind: &str, data: &Value) {
    match kind {
        "file" => put(at, &bytes_of_hex(data)),
        "dir" => folder(at),
        "link" => symlink(string(data).to_os().expect("a link's target is bytes"), at)
            .unwrap_or_else(|error| panic!("{} is linked: {error}", at.display())),
        "sparse" => {
            let Value::Integer(size) = data else {
                panic!("a sparse file's size is an integer, not {data:?}");
            };
            let size: u64 = size
                .to_string()
                .parse()
                .expect("a sparse file's size is a u64");
            // Extending a file past the soft `RLIMIT_FSIZE` ends the whole test process by a signal.
            let length = usize::try_from(size).expect("a sparse file's size is a usize");
            crate::fixtures::fits(length).unwrap_or_else(|error| {
                panic!(
                    "{} takes {size} bytes under the soft file size limit (RLIMIT_FSIZE): {error}",
                    at.display()
                )
            });
            File::create_new(at)
                .and_then(|file| file.set_len(size))
                .unwrap_or_else(|error| panic!("{} is sized: {error}", at.display()));
        }
        "absent" => {}
        other => panic!("an entry of kind {other}"),
    }
}

/// A case's scratch root with the stand-in launcher in it and the adapters' borrowed members. The
/// rerun's `target` names `judges-target` under the scratch root, and `environ` holds `JUDGES_MARK`,
/// which the stand-in copies.
struct Bench {
    root: Scratch,
    ctx: Committed,
    owning: Object,
    command: Vec<OsString>,
    target: PathBuf,
    environ: Environ,
}

const MARK: &str = "the bench's environ";

impl Bench {
    fn new() -> Self {
        let root = Scratch::new("readiness-judges");
        let shown = Text::from_os(root.0.as_os_str());
        assert_eq!(
            shown.repr(),
            format!("'{}'", root.0.display()),
            "the recorded sentences quote the scratch root as it stands, so TMPDIR holds no single quote, backslash, tab or other character that a quoted text escapes"
        );
        let launcher = root.0.join("stand-in.sh");
        put(&launcher, stand_in().as_bytes());
        Self {
            ctx: committed(&root.0),
            owning: members(head("owning")).clone(),
            command: vec![OsString::from(SH), launcher.into_os_string()],
            target: root.0.join("judges-target"),
            environ: vec![
                (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
                (OsString::from("JUDGES_MARK"), OsString::from(MARK)),
            ],
            root,
        }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.0.join(name)
    }

    fn text(&self, name: &str) -> Text {
        Text::from_os(self.at(name).as_os_str())
    }

    fn adapters(&self) -> Adapters<'_> {
        Adapters::new(
            &self.ctx,
            LANE,
            &self.owning,
            HIT_GATE,
            &self.command,
            &self.target,
            &self.environ,
        )
    }

    /// The bytes the stand-in last wrote beside itself under the suffix `what`, or `None` where no
    /// stand-in ran.
    fn handed(&self, what: &str) -> Option<Vec<u8>> {
        fs::read(self.at(&format!("stand-in.sh.{what}"))).ok()
    }
}

fn outcome(found: Result<Value, Refusal>) -> Value {
    match found {
        Ok(value) => object([("value", value)]),
        Err(refusal) if refusal.kind() == Kind::Refused => {
            object([("refusal", Value::String(refusal.sentence().clone()))])
        }
        Err(refusal) => object([("fault", Value::String(refusal.sentence().clone()))]),
    }
}

fn sorted(paths: &BTreeSet<OsString>) -> Value {
    let mut paths: Vec<&str> = paths
        .iter()
        .map(|path| path.to_str().expect("a case's path is UTF-8"))
        .collect();
    paths.sort_unstable();
    texts(paths)
}

/// `holds` asserts that `found` is the row's recorded outcome under `root`. For a row with
/// `differs`, the script writes its interpreter's or its system's text behind that marker and the
/// library its own: `holds` compares the library's refusal, code point for code point, with the
/// root-adjusted prefix, the marker itself, and `library_reason`'s translation of the root-adjusted
/// suffix. For a recorded fault, `holds` checks the fault kind; the case checks the fault's
/// sentence. `holds` splits the recorded sentence before replacing the root token, so marker text
/// in `root` cannot change the split point.
fn holds(row: &Object, found: &Value, root: &Path) {
    let name = name_of(row);
    let recorded = members(field(row, "expected"));
    let found = members(found);
    if recorded.get("fault").is_some() {
        assert!(
            found.get("fault").is_some(),
            "{name}: a fault, not {found:?}"
        );
        return;
    }
    let Some(Value::String(marker)) = row.get("differs") else {
        let expected = moved(field(row, "expected"), root);
        assert_eq!(found, members(&expected), "{name}");
        return;
    };
    let script = plain(
        recorded
            .get("refusal")
            .unwrap_or_else(|| panic!("{name}: a recorded refusal, not {recorded:?}")),
    );
    let marker = marker.to_str().expect("a marker is UTF-8");
    let (lead, reason) = script
        .split_once(marker)
        .unwrap_or_else(|| panic!("{name}: {script} holds {marker}"));
    let expected = text!(
        at_root(&Text::from(lead), root),
        marker,
        library_reason(row, &at_root(&Text::from(reason), root))
    );
    assert_eq!(
        found,
        members(&object([("refusal", Value::String(expected))])),
        "{name}"
    );
}

/// `at_root` replaces the recorder's scratch root in `text` with `root`.
fn at_root(text: &Text, root: &Path) -> Text {
    text.replace(string(head("root")), &Text::from_os(root.as_os_str()))
}

/// `not_json` maps a recorded interpreter reason after ` is not JSON: ` to the crate parser's reason
/// for the row's bytes. The parser refuses the list that would be level `json::MAX_DEPTH + 1` at
/// that list's bracket; the row's object is level 1 and its first list level 2.
fn not_json(row: &Object, script: &str) -> Option<Text> {
    match script {
        "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)" => {
            Some(Text::from("expected a key at byte 1"))
        }
        "'utf-8' codec can't decode byte 0xff in position 0: invalid start byte" => {
            Some(Text::from("the bytes are not UTF-8 from byte 0"))
        }
        "maximum recursion depth exceeded while decoding a JSON array from a unicode string" => {
            let data = bytes_of_hex(field(row, "data"));
            let first = data
                .windows(2)
                .position(|pair| pair == b"[[")
                .expect("the row nests lists");
            let refused = first + crate::json::MAX_DEPTH - 1;
            Some(text!(crate::json::DEPTH_REASON, " at byte ", refused))
        }
        _ => None,
    }
}

/// `library_reason` maps the recorded reason after a row's marker to the library's reason. A match
/// in `not_json` returns the crate parser's reason. A `surrogates not allowed` suffix returns the
/// library's sentence for a surrogate that names no file. For `Symlink loop from ` followed by the
/// decoded path's exact `repr()`, `library_reason` returns `symlink loop from ` followed by the
/// decoded path: its code points where the row's `path`, `file`, `evidence` or `output` has no
/// bytes or holds a NUL, since `resolved` then builds the sentence from the path's text, and
/// otherwise the path as `Display` writes it, each surrogate as the characters of its `\udcXX`
/// escape, since the walk's loop error is a `str`. For `[Errno N] <text>: '<path>'`, it returns
/// `<text>`.
fn library_reason(row: &Object, script: &Text) -> Text {
    let plain = script
        .to_str()
        .unwrap_or_else(|| panic!("a recorded reason is UTF-8: {script}"));
    if let Some(reason) = not_json(row, plain) {
        return reason;
    }
    if plain.ends_with("surrogates not allowed") {
        return Text::from("the path holds a surrogate that names no file");
    }
    if let Some(quoted) = plain.strip_prefix("Symlink loop from ") {
        let path = spelled_by(quoted);
        assert_eq!(path.repr(), quoted, "the quoted path spells {path}");
        let unwalkable = ["path", "file", "evidence", "output"]
            .iter()
            .filter_map(|member| row.get(member))
            .any(|input| match input {
                Value::String(input) => input
                    .to_os()
                    .is_none_or(|bytes| bytes.as_bytes().contains(&0)),
                _ => false,
            });
        return if unwalkable {
            text!("symlink loop from ", path)
        } else {
            text!("symlink loop from ", path.to_string())
        };
    }
    let system = plain
        .strip_prefix("[Errno ")
        .and_then(|rest| rest.split_once("] "))
        .and_then(|(_, rest)| rest.split_once(": '"))
        .map(|(text, _)| text);
    Text::from(system.unwrap_or_else(|| panic!("a reason the cases map: {script}")))
}

/// `spelled_by` decodes a quoted Python `repr` string: each unescaped character between the quotes
/// stands for itself, `\t`, `\n` and `\r` for their control characters, `\xXX`, `\uXXXX` and
/// `\UXXXXXXXX` for the code point of their digits, and a backslash ahead of another character for
/// that character.
fn spelled_by(literal: &str) -> Text {
    let inner = literal
        .strip_prefix(['\'', '"'])
        .and_then(|rest| rest.strip_suffix(['\'', '"']))
        .unwrap_or_else(|| panic!("a quoted text: {literal}"));
    let mut codes = Vec::new();
    let mut rest = inner.chars();
    while let Some(letter) = rest.next() {
        if letter != '\\' {
            codes.push(u32::from(letter));
            continue;
        }
        let escape = rest.next().expect("an escape names its character");
        let digits = |width: usize, rest: &mut std::str::Chars<'_>| {
            let digits: String = rest.take(width).collect();
            u32::from_str_radix(&digits, 16).expect("an escape's hexadecimal digits")
        };
        codes.push(match escape {
            't' => 9,
            'n' => 10,
            'r' => 13,
            'x' => digits(2, &mut rest),
            'u' => digits(4, &mut rest),
            'U' => digits(8, &mut rest),
            other => u32::from(other),
        });
    }
    Text::from_code_points(codes).expect("a quoted text spells code points")
}

fn controlled(row: &Object) {
    if let Some(control) = row.get("control") {
        let control = members(field(named(plain(control)), "expected"));
        assert!(
            control.get("value").is_some(),
            "{}: the control reads a value",
            name_of(row)
        );
        assert_ne!(
            Some(control),
            row.get("expected").map(members),
            "{}",
            name_of(row)
        );
    }
}

fn call(adapters: &mut Adapters<'_>, call: &str, path: &Text) -> Result<Value, Refusal> {
    match call {
        "gameday" => adapters.gameday(path),
        "rehearsal" => adapters.rehearsal(path),
        "hit_gate" => adapters.hit_gate(path),
        "rerun" => adapters.rerun(Some(path)),
        "evidence" => adapters
            .evidence(path, "acceptance evidence file")
            .map(|_| Value::Null),
        "tree" => adapters
            .tree(path)
            .map(|root| Value::String(Text::from_os(root.as_os_str()))),
        other => panic!("an adapter named {other}"),
    }
}

/// `single` sets up the row's `before` entries, then calls the row's adapter on fresh adapters.
/// Where `relative` is true it passes `file` as given; otherwise it passes `file` under the case's
/// root, where `make` places it unless its kind is `absent`. It checks the outcome, compares the
/// contents of `seen`, `opened` and `trees` after the call with the row's recorded values, and
/// checks `guard_output` for each output named in `guards`.
fn single(row: &Object) {
    let bench = Bench::new();
    let root = &bench.root.0;
    placed_before(&bench, row);
    let file = string(field(row, "file"));
    let path = if field(row, "relative") == &Value::Bool(true) {
        file.clone()
    } else {
        let kind = plain(field(row, "kind"));
        if kind != "absent" {
            let name = file.to_os().expect("a placed file's name is bytes");
            make(&root.join(name), kind, &moved(field(row, "data"), root));
        }
        text!(Text::from_os(root.as_os_str()), "/", file)
    };
    let mut adapters = bench.adapters();
    let found = outcome(call(&mut adapters, plain(field(row, "call")), &path));
    let name = name_of(row);
    holds(row, &found, root);
    controlled(row);
    let seen = Value::Object(adapters.seen().clone());
    assert_eq!(seen, moved(field(row, "seen"), root), "{name}: seen");
    let opened = sorted(adapters.opened());
    assert_eq!(opened, moved(field(row, "opened"), root), "{name}: opened");
    let trees = sorted(adapters.trees());
    assert_eq!(trees, moved(field(row, "trees"), root), "{name}: trees");
    guarded(&bench, &adapters, row);
}

fn placed_before(bench: &Bench, row: &Object) {
    for entry in row.get("before").map(items).unwrap_or_default() {
        let entry = items(entry);
        let name = string(&entry[0]).to_os().expect("an entry's name is bytes");
        let data = moved(&entry[2], &bench.root.0);
        make(&bench.root.0.join(name), plain(&entry[1]), &data);
    }
}

fn guarded(bench: &Bench, adapters: &Adapters<'_>, row: &Object) {
    guarded_with(bench, adapters, row, &[]);
}

fn guarded_with(bench: &Bench, adapters: &Adapters<'_>, row: &Object, named: &[PathBuf]) {
    for guard in row.get("guards").map(items).unwrap_or_default() {
        let guard = items(guard);
        let output = plain(&guard[0]);
        let found =
            outcome(guard_output(&bench.text(output), adapters, named).map(|()| Value::Null));
        let expected = moved(&guard[1], &bench.root.0);
        assert_eq!(found, expected, "{}: --output {output}", name_of(row));
    }
}

fn singles(case: &str) {
    for row in of_case(case) {
        single(row);
    }
}

/// `scene` builds the recorded scene under a fresh root on one set of adapters and judges each
/// `guard_output` row of `case` once, in the rows' order. Ahead of the first `guard_output` row of
/// any case whose row has `state` equal to `after the reads`, `scene` runs the recorded reads and
/// compares their results, the opened files and the trees with their recorded values. `scene` fails
/// if it reaches no `after the reads` row or judges no row.
fn scene(case: &str) {
    scene_of(case, |row| plain(field(row, "case")) == case);
}

fn scene_of(label: &str, judged: impl Fn(&Object) -> bool) {
    let bench = Bench::new();
    let root = &bench.root.0;
    for (name, entry) in members(head("scene")).iter() {
        let entry = items(entry);
        let name = name.to_str().expect("a scene's name is UTF-8");
        make(&bench.at(name), plain(&entry[0]), &entry[1]);
    }
    let mut adapters = bench.adapters();
    let (mut read, mut checked) = (false, 0);
    for row in rows().filter(|row| plain(field(row, "call")) == "guard_output") {
        if !read && plain(field(row, "state")) == "after the reads" {
            let recorded = members(head("scene_read"));
            let results = items(field(recorded, "results"));
            for (step, result) in items(head("reads")).iter().zip(results) {
                let step = items(step);
                adapters.forget();
                let found = outcome(call(
                    &mut adapters,
                    plain(&step[0]),
                    &bench.text(plain(&step[1])),
                ));
                assert_eq!(
                    found,
                    moved(result, root),
                    "the scene's read of {:?}",
                    step[1]
                );
            }
            assert_eq!(results.len(), items(head("reads")).len());
            read = true;
            let opened = moved(field(recorded, "opened"), root);
            assert_eq!(
                sorted(adapters.opened()),
                opened,
                "the scene's opened files"
            );
            let trees = moved(field(recorded, "trees"), root);
            assert_eq!(sorted(adapters.trees()), trees, "the scene's trees");
        }
        if !judged(row) {
            continue;
        }
        let output = string(&moved(field(row, "output"), root)).clone();
        let named: Vec<PathBuf> = items(&moved(field(row, "named"), root))
            .iter()
            .map(|path| PathBuf::from(string(path).to_os().expect("a named path is bytes")))
            .collect();
        let found = outcome(guard_output(&output, &adapters, &named).map(|()| Value::Null));
        holds(row, &found, root);
        controlled(row);
        if let Some(fault) = members(&found).get("fault") {
            assert_eq!(fault, &evidence_fault(&named), "{}", name_of(row));
        }
        checked += 1;
    }
    assert!(read && checked > 0, "the scene judges the rows of {label}");
}

/// `evidence_fault` is the sentence of the fault `guard_output` gives for the one path of `named`,
/// which holds a NUL or names a link to itself.
fn evidence_fault(named: &[PathBuf]) -> Value {
    let [path] = named else {
        panic!("one named path, not {named:?}");
    };
    let reason = if path.as_os_str().as_bytes().contains(&0) {
        "embedded null byte".to_owned()
    } else {
        format!("symlink loop from {}", path.display())
    };
    Value::String(text!(
        "the evidence path ",
        Text::from_os(path.as_os_str()).repr(),
        " does not resolve: ",
        reason.as_str()
    ))
}

const RUN_RECORD_CASE: &str = "a_run_record_is_parsed_with_its_digest_and_date";
const TYPED: &str = "a_run_record_with_a_repeated_key_or_a_field_off_its_type_is_refused";
const REHEARSAL: &str = "a_rehearsal_record_is_hashed_from_its_bytes_whatever_they_hold";
const HIT: &str = "the_hit_gates_receipt_carries_the_owning_maps_entry_as_its_judge_digest";
const RESOLVED: &str =
    "resolved_refuses_a_nul_a_surrogate_and_a_link_loop_beside_paths_that_resolve";
const RERUN: &str = "the_rerun_adapter_judges_the_named_directory_and_keeps_the_output_out_of_it";
const TWICE: &str = "a_tree_named_twice_is_recorded_once";
const OUTPUT: &str = "an_output_naming_a_file_or_a_lane_tree_a_judge_read_is_refused";
const COMMITTED: &str =
    "an_output_naming_a_committed_input_or_a_file_the_acceptance_inputs_name_is_refused";
const SPELLED: &str = "an_output_spelled_by_other_bytes_of_a_recorded_path_is_evidence";
const NESTED: &str =
    "a_record_nested_past_the_interpreters_recursion_is_read_within_the_parsers_bound";
const EXACT: &str = "an_output_is_held_to_the_exact_bytes_of_the_paths_recorded";
const WALK: &str = "a_link_in_progress_is_keyed_by_the_paths_text_as_spelled";
const TREE: &str = "the_reruns_tree_is_the_path_the_spelled_walk_gives_its_evidence";
const FOLD: &str = "the_path_behind_a_link_loop_is_normalized_under_the_root_the_walk_gives";
const EVIDENCE: &str = "evidence_records_the_file_its_path_resolves_to";
const NAMED: &str = "a_named_or_a_pinned_path_is_held_to_the_exact_bytes_it_resolves_to";
const CASES: [&str; 17] = [
    RUN_RECORD_CASE,
    TYPED,
    REHEARSAL,
    HIT,
    RESOLVED,
    RERUN,
    TWICE,
    OUTPUT,
    COMMITTED,
    SPELLED,
    NESTED,
    EXACT,
    WALK,
    TREE,
    FOLD,
    EVIDENCE,
    NAMED,
];

#[test]
fn every_row_names_a_case_of_this_file_once_by_its_name() {
    let mut names = BTreeSet::new();
    for row in rows() {
        assert!(
            names.insert(name_of(row).to_owned()),
            "{} is named once",
            name_of(row)
        );
        assert!(
            CASES.contains(&plain(field(row, "case"))),
            "{}",
            name_of(row)
        );
    }
    for case in CASES {
        of_case(case);
    }
}

#[test]
fn the_rows_file_names_the_recorded_context_and_the_modules_it_loaded() {
    assert_eq!(plain(head("context")), record_support::CONTEXT_FILE);
    let modules = members(head("modules"));
    assert!(modules.get("scripts/readiness.py").is_some(), "{modules:?}");
    assert!(modules.get("scripts/hit-gate.py").is_some(), "{modules:?}");
    assert!(members(head("owning")).get(HIT_GATE).is_some());
}

#[test]
fn a_run_record_is_parsed_with_its_digest_and_date() {
    singles(RUN_RECORD_CASE);
}

#[test]
fn a_run_record_with_a_repeated_key_or_a_field_off_its_type_is_refused() {
    singles(TYPED);
}

/// Reading the rehearsal record marks its path as evidence: `guard_output` refuses that path as an
/// existing entry before the read and as evidence after the read. The row of a relative name of
/// 256 letters reaches the open in the directory the tests start in, whose file system refuses a
/// name of more than 255 bytes whatever entries it holds.
#[test]
fn a_rehearsal_record_is_hashed_from_its_bytes_whatever_they_hold() {
    singles(REHEARSAL);
    let row = named("a rehearsal record");
    let bench = Bench::new();
    let path = bench.text("rehearsal.txt");
    make(&bench.at("rehearsal.txt"), "file", field(row, "data"));
    let mut adapters = bench.adapters();
    let read =
        |adapters: &Adapters<'_>| outcome(guard_output(&path, adapters, &[]).map(|()| Value::Null));
    let unread = read(&adapters);
    adapters
        .rehearsal(&path)
        .expect("the rehearsal record is hashed");
    let refused = read(&adapters);
    assert!(
        plain(field(members(&unread), "refusal")).ends_with(
            "names an existing entry: the judge creates its receipt and replaces no file"
        )
    );
    assert!(plain(field(members(&refused), "refusal")).ends_with("names evidence this run read"));
}

/// `read` records the digest in `seen` before the run record's check refuses the bytes, and a path
/// that opens no file leaves `seen` empty.
#[test]
fn a_refused_input_names_the_digest_of_the_bytes_it_refused() {
    let row = named("a run record that is a list");
    single(row);
    let seen = members(field(row, "seen"));
    let digest = python::hexdigest(&bytes_of_hex(field(row, "data")));
    assert_eq!(
        seen.iter()
            .map(|(_, digest)| plain(digest))
            .collect::<Vec<_>>(),
        [digest.as_str()]
    );
    let absent = named("an absent run record");
    single(absent);
    assert!(members(field(absent, "seen")).is_empty());
}

#[test]
fn the_hit_gates_receipt_carries_the_owning_maps_entry_as_its_judge_digest() {
    singles(HIT);
    let bare = named("a bare campaign");
    let recorded = members(field(members(field(bare, "expected")), "value"));
    let receipt = members(field(recorded, "receipt"));
    assert_eq!(
        receipt.get("judge_sha256"),
        members(head("owning")).get(HIT_GATE)
    );
    let mut bench = Bench::new();
    make(&bench.at("hit.json"), "file", field(bare, "data"));
    let path = bench.text("hit.json");
    let other = Value::String(Text::from("e".repeat(64).as_str()));
    bench.owning.insert(HIT_GATE, other.clone());
    let found = bench
        .adapters()
        .hit_gate(&path)
        .expect("the campaign is judged");
    let mut expected = receipt.clone();
    expected.insert("judge_sha256", other);
    let found = members(&found);
    assert_eq!(field(found, "receipt"), &Value::Object(expected.clone()));
    let identity = members(field(found, "identity"));
    let recorded_identity = members(field(recorded, "identity"));
    let digest = Value::String(Text::from(canonical(&Value::Object(expected)).as_str()));
    assert_eq!(identity.get("receipt_sha256"), Some(&digest));
    assert_ne!(
        identity.get("receipt_sha256"),
        recorded_identity.get("receipt_sha256")
    );
    assert_eq!(
        identity.get("campaign_sha256"),
        recorded_identity.get("campaign_sha256")
    );
    bench.owning.remove(HIT_GATE);
    for name in [
        "a campaign that repeats a key",
        "a campaign that is no JSON",
    ] {
        let row = named(name);
        make(
            &bench.at(plain(field(row, "file"))),
            "file",
            field(row, "data"),
        );
        let found = bench
            .adapters()
            .hit_gate(&bench.text(plain(field(row, "file"))));
        holds(row, &outcome(found), &bench.root.0);
    }
    let mut adapters = bench.adapters();
    let fault = adapters
        .hit_gate(&path)
        .expect_err("an owning map without the hit gate's judge");
    assert_eq!(fault.kind(), Kind::Fault, "{fault}");
    assert_eq!(
        fault.sentence(),
        &Text::from("the owning judges hold no digest under hit-gate.py")
    );
    assert_eq!(
        adapters
            .seen()
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>(),
        std::slice::from_ref(&path)
    );
    bench.owning.insert(HIT_GATE, Value::Null);
    let fault = bench
        .adapters()
        .hit_gate(&path)
        .expect_err("an owning map whose entry is no text");
    assert_eq!(fault.kind(), Kind::Fault, "{fault}");
}

#[test]
fn the_hit_gates_judge_digest_is_the_entry_under_the_name_the_adapters_take() {
    let bare = named("a bare campaign");
    let mut bench = Bench::new();
    make(&bench.at("hit.json"), "file", field(bare, "data"));
    let path = bench.text("hit.json");
    let other = Value::String(Text::from("d".repeat(64).as_str()));
    bench.owning.insert("judge-x.py", other.clone());
    let digest = |name: &str| {
        let found = Adapters::new(
            &bench.ctx,
            LANE,
            &bench.owning,
            name,
            &bench.command,
            &bench.target,
            &bench.environ,
        )
        .hit_gate(&path)
        .expect("the campaign is judged");
        field(members(field(members(&found), "receipt")), "judge_sha256").clone()
    };
    assert_eq!(digest("judge-x.py"), other);
    assert_eq!(&digest(HIT_GATE), field(members(head("owning")), HIT_GATE));
}

fn resolved_row(row: &Object, root: &Path) {
    let path = moved(field(row, "path"), root);
    let found = outcome(
        resolved(string(&path), plain(field(row, "what")))
            .map(|path| Value::String(Text::from_os(path.as_os_str()))),
    );
    holds(row, &found, root);
    controlled(row);
}

#[test]
fn resolved_refuses_a_nul_a_surrogate_and_a_link_loop_beside_paths_that_resolve() {
    let bench = Bench::new();
    let root = &bench.root.0;
    make(
        &bench.at("present.json"),
        "file",
        &Value::String(Text::from("7b7d")),
    );
    symlink(bench.at("present.json"), bench.at("link-to-present")).expect("the link is made");
    symlink(bench.at("loop"), bench.at("loop")).expect("the loop is made");
    let off_utf_8 = OsStr::from_bytes(b"lo\xff");
    symlink(off_utf_8, root.join(off_utf_8)).expect("the loop named off UTF-8 is made");
    for row in of_case(RESOLVED) {
        resolved_row(row, root);
    }
    let nul = text!(Text::from_os(root.as_os_str()), "/x\0y");
    let bytes = nul.to_os().expect("a NUL is a byte");
    assert!(paths::resolve(Path::new(&bytes)).is_ok());
    let refusal = resolved(&nul, "lane evidence").expect_err("a path with a NUL");
    assert_eq!(
        refusal.sentence(),
        &text!(
            "lane evidence ",
            nul.repr(),
            " does not resolve: embedded null byte"
        )
    );
}

/// The stand-in launcher starts for the evidence directory and for a link to it, and receives the
/// bytes of the context's game-day catalog and fault-injection profiles that the recorder's stand-in
/// received, the case's original evidence path, a build path under the bench's `target` that
/// names a directory while the launcher runs, the bench's `JUDGES_MARK`, the recorded option
/// words, the recorded bare options and the recorded last word, `--identity`. Once the rerun has
/// returned, the build path names no entry and the bench's `target` is empty. `guard_output`
/// treats the evidence directory as a tree: it refuses an output inside the directory and admits a
/// sibling.
#[test]
fn the_rerun_adapter_judges_the_named_directory_and_keeps_the_output_out_of_it() {
    let handed = members(head("handed"));
    assert_eq!(plain(head("last")), "--identity");
    for row in of_case(RERUN) {
        let name = name_of(row);
        let bench = Bench::new();
        let root = &bench.root.0;
        let evidence = match field(row, "evidence") {
            Value::Null => None,
            evidence => Some(bench.text(plain(evidence))),
        };
        if name == "an evidence directory" {
            folder(&bench.at("evidence"));
        }
        placed_before(&bench, row);
        let mut adapters = bench.adapters();
        let found = outcome(adapters.rerun(evidence.as_ref()));
        holds(row, &found, root);
        controlled(row);
        assert_eq!(
            sorted(adapters.trees()),
            moved(field(row, "trees"), root),
            "{name}"
        );
        guarded(&bench, &adapters, row);
        let started = field(row, "started") == &Value::Bool(true);
        assert_eq!(
            bench.handed("profiles").is_some(),
            started,
            "{name}: the stand-in started"
        );
        assert_eq!(
            bench.handed("evidence").is_some(),
            started,
            "{name}: the stand-in wrote its evidence"
        );
        if !started {
            continue;
        }
        let passed = evidence.as_ref().expect("a started row names its evidence");
        assert_eq!(
            bench.handed("evidence"),
            passed.to_os().map(|path| path.into_vec()),
            "{name}: the evidence path as written"
        );
        let build = bench
            .handed("build")
            .expect("the stand-in wrote its build path");
        let build = PathBuf::from(OsString::from_vec(build));
        assert!(
            build.starts_with(&bench.target) && build != bench.target,
            "{name}: {} lies under {}",
            build.display(),
            bench.target.display()
        );
        assert_eq!(
            bench.handed("standing"),
            Some(b"directory".to_vec()),
            "{name}: a directory stands at the build path while the stand-in runs"
        );
        let removed = fs::symlink_metadata(&build).map_err(|error| error.kind());
        assert_eq!(
            removed.err(),
            Some(std::io::ErrorKind::NotFound),
            "{name}: the rerun removes {}",
            build.display()
        );
        let left = fs::read_dir(&bench.target)
            .expect("the target is listed")
            .count();
        assert_eq!(left, 0, "{name}: the rerun leaves its target empty");
        assert_eq!(
            bench.handed("mark"),
            Some(MARK.as_bytes().to_vec()),
            "{name}"
        );
        for list in ["words", "bare"] {
            let recorded: String = items(head(list))
                .iter()
                .map(|word| format!("{}\n", plain(word)))
                .collect();
            assert_eq!(
                bench.handed(list),
                Some(recorded.into_bytes()),
                "{name}: the recorded {list}"
            );
        }
        assert_eq!(
            bench.handed("last"),
            Some(plain(head("last")).as_bytes().to_vec()),
            "{name}: the last word"
        );
        let profiles = bench
            .handed("profiles")
            .expect("the stand-in copied the profiles");
        assert_eq!(profiles, plain(field(handed, "profiles")).as_bytes());
        let catalog = bench
            .handed("catalog")
            .expect("the stand-in copied the catalog");
        assert_eq!(catalog, plain(field(handed, "catalog")).as_bytes());
        let parsed = recovery_packages::parse(&profiles, &Text::from("profiles"));
        assert_eq!(parsed.as_ref(), Ok(&bench.ctx.context.fis));
        if name != "an evidence directory" {
            continue;
        }
        let inside = bench.text("evidence/receipt.json");
        let refusal = guard_output(&inside, &adapters, &[]).expect_err("an output in the tree");
        assert!(
            refusal
                .sentence()
                .ends_with(&Text::from("names evidence this run read"))
        );
        guard_output(&bench.text("receipt.json"), &adapters, &[]).expect("an output beside it");
    }
    let bench = Bench::new();
    let ctx = &bench.ctx.context;
    let catalog = ctx.gamedays.clone().unwrap_or(Value::Null);
    let direct = rerun(
        &bench.command,
        &bench.target,
        None,
        &catalog,
        &ctx.fis,
        &bench.environ,
    );
    assert_eq!(bench.adapters().rerun(None), direct);
}

/// The launcher receives the same catalog bytes as the script's rerun wrote; the case with the
/// catalog present serves as the control.
#[test]
fn an_absent_game_day_catalog_reaches_the_rerun_as_null() {
    let handed = members(head("handed"));
    for (absent, expected) in [(false, "catalog"), (true, "catalog_absent")] {
        let mut bench = Bench::new();
        if absent {
            bench.ctx.context.gamedays = None;
        }
        folder(&bench.at("evidence"));
        bench
            .adapters()
            .rerun(Some(&bench.text("evidence")))
            .expect("the rerun runs");
        let catalog = bench
            .handed("catalog")
            .expect("the stand-in copied the catalog");
        assert_eq!(
            catalog,
            plain(field(handed, expected)).as_bytes(),
            "{expected}"
        );
    }
    assert_eq!(plain(field(handed, "catalog_absent")), "null");
}

#[test]
fn the_hit_gates_receipt_names_the_acceptance_contexts_manifest_digest() {
    let bare = named("a bare campaign");
    let mut bench = Bench::new();
    make(&bench.at("hit.json"), "file", field(bare, "data"));
    let path = bench.text("hit.json");
    let judged = |bench: &Bench| {
        bench
            .adapters()
            .hit_gate(&path)
            .expect("the campaign is judged")
    };
    let digest =
        |found: &Value| field(members(field(members(found), "receipt")), "manifest_sha256").clone();
    let baseline = judged(&bench);
    assert_eq!(
        Value::String(Text::from(
            bench.ctx.acceptance_ctx.manifest_sha256.as_str()
        )),
        digest(&baseline)
    );
    bench.ctx.acceptance_ctx.manifest_sha256 = "f".repeat(64);
    let changed = judged(&bench);
    assert_eq!(
        digest(&changed),
        Value::String(Text::from("f".repeat(64).as_str()))
    );
    assert_ne!(digest(&changed), digest(&baseline));
    let identity = |found: &Value| members(field(members(found), "identity")).clone();
    let receipt = field(members(&changed), "receipt");
    assert_eq!(
        identity(&changed).get("receipt_sha256"),
        Some(&Value::String(Text::from(canonical(receipt).as_str())))
    );
    assert_ne!(
        identity(&changed).get("receipt_sha256"),
        identity(&baseline).get("receipt_sha256")
    );
    assert_eq!(
        identity(&changed).get("campaign_sha256"),
        identity(&baseline).get("campaign_sha256")
    );
}

#[test]
fn a_file_recorded_as_evidence_is_refused_as_an_output_and_a_refused_path_records_nothing() {
    let bench = Bench::new();
    let sizing = bench.text("sizing.json");
    let mut adapters = bench.adapters();
    guard_output(&sizing, &adapters, &[]).expect("no file of the run is there");
    let file = adapters
        .evidence(&sizing, "acceptance evidence file")
        .expect("the path resolves");
    assert_eq!(file.as_os_str(), bench.at("sizing.json").as_os_str());
    let refusal = guard_output(&sizing, &adapters, &[]).expect_err("the recorded file");
    assert!(
        refusal
            .sentence()
            .ends_with(&Text::from("names evidence this run read"))
    );
    let nul = text!(Text::from_os(bench.root.0.as_os_str()), "/x\0.json");
    let refused = adapters
        .evidence(&nul, "acceptance evidence file")
        .expect_err("a path with a NUL");
    assert!(
        refused
            .sentence()
            .ends_with(&Text::from("does not resolve: embedded null byte"))
    );
    assert_eq!(
        adapters.opened().iter().collect::<Vec<_>>(),
        [bench.at("sizing.json").as_os_str()],
        "the refused path adds no member"
    );
    assert!(
        adapters.seen().is_empty(),
        "evidence records no digest in seen"
    );
    assert!(adapters.trees().is_empty());
}

#[test]
fn read_returns_the_bytes_it_records_and_tree_the_directory_it_records() {
    let row = named("a rehearsal record");
    let bench = Bench::new();
    make(&bench.at("bytes.bin"), "file", field(row, "data"));
    folder(&bench.at("lane"));
    symlink("lane", bench.at("lane-link")).expect("the link is made");
    let mut adapters = bench.adapters();
    let data = adapters
        .read(&bench.text("bytes.bin"), "a file")
        .expect("the file is read");
    assert_eq!(data, bytes_of_hex(field(row, "data")));
    let recorded = field(
        members(field(members(field(row, "expected")), "value")),
        "record_sha256",
    );
    assert_eq!(
        adapters.seen().get_text(&bench.text("bytes.bin")),
        Some(recorded)
    );
    let tree = adapters
        .tree(&bench.text("lane-link"))
        .expect("the tree resolves");
    assert_eq!(tree.as_os_str(), bench.at("lane").as_os_str());
    assert_eq!(
        adapters.trees().iter().collect::<Vec<_>>(),
        [bench.at("lane").as_os_str()]
    );
}

#[test]
fn a_tree_named_twice_is_recorded_once() {
    let row = named("the evidence directory named twice");
    let bench = Bench::new();
    let root = &bench.root.0;
    for name in ["evidence", "evidence-2"] {
        folder(&bench.at(name));
    }
    let mut adapters = bench.adapters();
    for name in ["evidence", "evidence"] {
        adapters
            .rerun(Some(&bench.text(name)))
            .expect("the rerun runs");
    }
    assert_eq!(sorted(adapters.trees()), moved(field(row, "trees"), root));
    adapters
        .rerun(Some(&bench.text("evidence-2")))
        .expect("the rerun runs");
    assert_eq!(
        adapters.trees().len(),
        2,
        "a second directory is a second tree"
    );
}

#[test]
fn an_output_naming_a_file_or_a_lane_tree_a_judge_read_is_refused() {
    scene(OUTPUT);
}

/// `guard_output` refuses an output path that matches one of the six `PINS` paths under the
/// context's root, whether or not a file stands there, and admits each with `.other` appended.
#[test]
fn an_output_naming_a_committed_input_or_a_file_the_acceptance_inputs_name_is_refused() {
    scene(COMMITTED);
    let bench = Bench::new();
    let adapters = bench.adapters();
    for present in [false, true] {
        for (_, file, _) in PINS {
            let pinned = bench.root.0.join(file);
            if present {
                let mut dir = bench.root.0.clone();
                for part in Path::new(file)
                    .parent()
                    .into_iter()
                    .flat_map(Path::components)
                {
                    dir.push(part);
                    if !dir.exists() {
                        folder(&dir);
                    }
                }
                put(&pinned, b"{}");
            }
            let output = Text::from_os(pinned.as_os_str());
            let refusal = guard_output(&output, &adapters, &[]).expect_err("a pinned path");
            assert_eq!(
                refusal.sentence(),
                &text!("--output ", output.repr(), " names evidence this run read"),
                "{file}, a file there: {present}"
            );
            let beside = text!(output, ".other");
            guard_output(&beside, &adapters, &[])
                .unwrap_or_else(|refusal| panic!("{file}: {refusal}"));
        }
    }
}

#[test]
fn a_pinned_path_is_judged_resolved_and_one_behind_a_loop_is_a_fault() {
    let target = |bench: &Bench| bench.text("elsewhere/measurement/acceptance.json");
    let plain_root = Bench::new();
    guard_output(&target(&plain_root), &plain_root.adapters(), &[]).expect("no pin is there");
    let linked = Bench::new();
    folder(&linked.at("elsewhere"));
    symlink("elsewhere", linked.at("verification")).expect("the link is made");
    let refusal = guard_output(&target(&linked), &linked.adapters(), &[])
        .expect_err("the pinned path's target");
    assert!(
        refusal
            .sentence()
            .ends_with(&Text::from("names evidence this run read"))
    );
    let receipt = plain_root.text("receipt.json");
    guard_output(&receipt, &plain_root.adapters(), &[]).expect("no loop is there");
    let looped = Bench::new();
    symlink("docs", looped.at("docs")).expect("the loop is made");
    let fault = guard_output(&looped.text("receipt.json"), &looped.adapters(), &[])
        .expect_err("a pinned path behind a loop");
    assert_eq!(fault.kind(), Kind::Fault, "{fault}");
    let docs = looped.text("docs");
    let first = PINS
        .iter()
        .map(|(_, file, _)| looped.text(file))
        .find(|pinned| pinned.starts_with(&text!(docs, "/")))
        .expect("a pinned file lies under docs");
    assert_eq!(
        fault.sentence(),
        &text!(
            "the evidence path ",
            first.repr(),
            " does not resolve: symlink loop from ",
            first
        )
    );
    let nul = looped.text("receipt\0.json");
    let refusal = guard_output(&nul, &looped.adapters(), &[])
        .expect_err("an output with a NUL ahead of the pinned loop");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.sentence(),
        &text!(
            "--output ",
            nul.repr(),
            " does not resolve: embedded null byte"
        )
    );
}

#[test]
fn forget_leaves_seen_to_the_current_call_and_opened_keeps_each_file_once() {
    let full = named("a rehearsal record");
    let empty = named("an empty rehearsal record");
    let digest = |row: &Object| {
        field(
            members(field(members(field(row, "expected")), "value")),
            "record_sha256",
        )
        .clone()
    };
    let bench = Bench::new();
    make(&bench.at("a.txt"), "file", field(full, "data"));
    make(&bench.at("b.txt"), "file", field(empty, "data"));
    folder(&bench.at("lane"));
    let (a, b) = (bench.text("a.txt"), bench.text("b.txt"));
    let read = |adapters: &Adapters<'_>| {
        adapters
            .seen()
            .iter()
            .map(|(key, digest)| (key.clone(), digest.clone()))
            .collect::<Vec<_>>()
    };
    let mut adapters = bench.adapters();
    adapters
        .tree(&bench.text("lane"))
        .expect("the tree resolves");
    adapters.rehearsal(&b).expect("b is read");
    adapters.rehearsal(&a).expect("a is read");
    assert_eq!(
        read(&adapters),
        [(b.clone(), digest(empty)), (a.clone(), digest(full))],
        "no forget: both reads stand in the order read"
    );
    adapters.forget();
    adapters.rehearsal(&b).expect("b is read");
    assert_eq!(read(&adapters), [(b.clone(), digest(empty))]);
    fs::remove_file(bench.at("a.txt")).expect("a is removed");
    make(&bench.at("a.txt"), "file", field(empty, "data"));
    adapters.forget();
    adapters.rehearsal(&a).expect("a is read again");
    assert_eq!(
        read(&adapters),
        [(a, digest(empty))],
        "the second bytes of a"
    );
    assert_eq!(adapters.opened().len(), 2);
    assert_eq!(
        adapters.trees().iter().collect::<Vec<_>>(),
        [bench.at("lane").as_os_str()],
        "forget keeps the trees"
    );
    let inside = bench.text("lane/absent.json");
    let refusal = guard_output(&inside, &adapters, &[]).expect_err("an output in the tree");
    assert_eq!(
        refusal.sentence(),
        &text!("--output ", inside.repr(), " names evidence this run read")
    );
    guard_output(&inside, &bench.adapters(), &[]).expect("no tree is recorded");
}

/// Each refusal's row and its control, which changes only the input the refusal's rule reads, run
/// through the same helper: the row yields the recorded refusal and the control a value.
#[test]
fn each_refusal_fires_alone_beside_its_control() {
    let rows = [
        ("a path with a NUL", " does not resolve: embedded null byte"),
        (
            "a run record that is a list",
            "the game-day run record is no object",
        ),
        (
            "a run record whose verdict is a list",
            "the game-day run record's ['verdict'] are not text",
        ),
        (
            "--output 'record.json' named [] after the reads",
            " names evidence this run read",
        ),
        (
            "--output 'unread.json' named [] after the reads",
            " names an existing entry: ",
        ),
    ];
    let mut outputs = BTreeSet::new();
    for (name, sentence) in rows {
        let row = named(name);
        let refusal = plain(field(members(field(row, "expected")), "refusal"));
        assert!(refusal.contains(sentence), "{refusal}");
        let control = named(plain(field(row, "control")));
        match plain(field(row, "call")) {
            "resolved" => {
                let bench = Bench::new();
                resolved_row(row, &bench.root.0);
                resolved_row(control, &bench.root.0);
            }
            "gameday" => {
                single(row);
                single(control);
            }
            _ => {
                outputs.insert(name_of(row));
                outputs.insert(name_of(control));
            }
        }
    }
    scene_of("the guard's refusals", |row| outputs.contains(name_of(row)));
}

/// `guard_output` compares resolved paths by their bytes: an output spelled with the decoded form of
/// the escaped bytes of a file read or a tree recorded is evidence, where the recorded rows hold the
/// script's refusal of an existing entry and its admission of an absent path in the tree. For the
/// rerun's row the case records the tree in-process through `Adapters::tree`.
#[test]
fn an_output_spelled_by_other_bytes_of_a_recorded_path_is_evidence() {
    for row in of_case(SPELLED) {
        let bench = Bench::new();
        let root = &bench.root.0;
        let file = string(field(row, "file"));
        let name = file.to_os().expect("a placed file's name is bytes");
        make(
            &root.join(&name),
            plain(field(row, "kind")),
            field(row, "data"),
        );
        let path = text!(Text::from_os(root.as_os_str()), "/", file);
        let mut adapters = bench.adapters();
        let tree = plain(field(row, "call")) == "rerun";
        if tree {
            adapters.tree(&path).expect("the tree resolves");
        } else {
            let found = outcome(call(&mut adapters, plain(field(row, "call")), &path));
            holds(row, &found, root);
        }
        spelled_state(row, root, &adapters);
    }
}

fn names_evidence(output: &Text) -> Value {
    let sentence = text!("--output ", output.repr(), " names evidence this run read");
    object([("refusal", Value::String(sentence))])
}

fn names_an_entry(output: &Text) -> Value {
    let sentence = text!(
        "--output ",
        output.repr(),
        " names an existing entry: the judge creates its receipt and replaces no file"
    );
    object([("refusal", Value::String(sentence))])
}

fn admitted(row: &Object) -> Vec<(&str, bool)> {
    items(field(row, "guards"))
        .iter()
        .map(|guard| {
            let guard = items(guard);
            (plain(&guard[0]), members(&guard[1]).get("value").is_some())
        })
        .collect()
}

/// The library refuses as evidence the one output spelled by the decoded form of the recorded
/// path, where the script refuses an existing file as an existing entry and admits an absent path
/// in a tree.
fn spelled_state(row: &Object, root: &Path, adapters: &Adapters<'_>) {
    let tree = plain(field(row, "call")) == "rerun";
    let seen = Value::Object(adapters.seen().clone());
    assert_eq!(
        seen,
        moved(field(row, "seen"), root),
        "{}: seen",
        name_of(row)
    );
    let bytes = |key: &str| -> Vec<OsString> {
        items(&moved(field(row, key), root))
            .iter()
            .map(|path| string(path).to_os().expect("a recorded path is bytes"))
            .collect()
    };
    let held = |paths: &BTreeSet<OsString>| -> Vec<OsString> { paths.iter().cloned().collect() };
    assert_eq!(held(adapters.opened()), bytes("opened"), "{}", name_of(row));
    assert_eq!(held(adapters.trees()), bytes("trees"), "{}", name_of(row));
    let mut differing = 0;
    for guard in items(field(row, "guards")) {
        let guard = items(guard);
        let output = text!(Text::from_os(root.as_os_str()), "/", string(&guard[0]));
        let found = outcome(guard_output(&output, adapters, &[]).map(|()| Value::Null));
        let script = moved(&guard[1], root);
        if output.ends_with(&Text::from("receipt.json")) || output.to_str().is_none() {
            assert_eq!(found, script, "{}: {output}", name_of(row));
            continue;
        }
        differing += 1;
        assert_eq!(found, names_evidence(&output));
        let answer = if tree {
            object([("value", Value::Null)])
        } else {
            names_an_entry(&output)
        };
        assert_eq!(script, answer, "{}: the script's answer", name_of(row));
    }
    assert_eq!(
        differing,
        1,
        "{}: one guard where the library and the script differ",
        name_of(row)
    );
}

#[test]
fn a_rerun_of_evidence_named_by_escaped_bytes_records_the_tree_of_those_bytes() {
    let row = named("an evidence directory named by escaped bytes");
    let bench = Bench::new();
    let root = &bench.root.0;
    let file = string(field(row, "file"));
    folder(&root.join(file.to_os().expect("an escaped name is bytes")));
    let path = text!(Text::from_os(root.as_os_str()), "/", file);
    let mut adapters = bench.adapters();
    let found = outcome(adapters.rerun(Some(&path)));
    holds(row, &found, root);
    assert_eq!(
        bench.handed("evidence"),
        path.to_os().map(OsString::into_vec),
        "the escaped bytes reach the stand-in"
    );
    spelled_state(row, root, &adapters);
}

/// A path that resolves with two leading slashes differs from the same path with one, in `opened`
/// and in `trees`: each row's guards hold an output the script admits beside one it refuses.
#[test]
fn an_output_is_held_to_the_exact_bytes_of_the_paths_recorded() {
    singles(EXACT);
    for row in of_case(EXACT) {
        let outcomes: Vec<bool> = admitted(row)
            .iter()
            .map(|(_, admitted)| *admitted)
            .collect();
        assert!(
            outcomes.contains(&true) && outcomes.contains(&false),
            "{}: an admitted output and a refused one",
            name_of(row)
        );
    }
}

/// A tree at a root holds the paths under that root alone, and a tree below a root the paths under
/// it by whole components.
#[test]
fn a_path_lies_inside_a_tree_by_whole_components_of_its_exact_bytes() {
    for (path, tree, expected) in [
        ("/a/b", "/a", true),
        ("/a", "/a", true),
        ("/ab", "/a", false),
        ("/a", "/a/b", false),
        ("//a/b", "/a", false),
        ("/a/b", "//a", false),
        ("//a/b", "//a", true),
        ("/a", "/", true),
        ("/", "/", true),
        ("//a", "/", false),
        ("//a", "//", true),
        ("/a", "//", false),
    ] {
        assert_eq!(
            inside(path.as_bytes(), tree.as_bytes()),
            expected,
            "{path} inside {tree}"
        );
    }
}

/// `beside_its_plain_spelling` returns the row named by the `plain` member of `row`. It requires both
/// rows to have equal `before` fields, and the field named by `path` of `row` to be the returned
/// row's with one or more occurrences of `é` written as the surrogates U+DCC3 U+DCA9.
fn beside_its_plain_spelling(row: &Object, path: &str) -> &'static Object {
    let decoded = named(plain(field(row, "plain")));
    assert!(decoded.get("plain").is_none(), "{}", name_of(decoded));
    assert_eq!(field(row, "before"), field(decoded, "before"));
    let (spelled, unspelled) = (string(field(row, path)), string(field(decoded, path)));
    assert_ne!(spelled, unspelled, "{}: two spellings", name_of(row));
    let escapes = Text::from_code_points([0xdcc3, 0xdca9]).expect("two code points of a text");
    assert_eq!(escapes.to_os(), Text::from("é").to_os());
    assert_eq!(
        &spelled.replace(&escapes, &Text::from("é")),
        unspelled,
        "{}: one path's bytes",
        name_of(row)
    );
    decoded
}

/// The path walk keys a link still being resolved by the path's text as spelled, so a path that spells
/// valid UTF-8 bytes by surrogate escapes reaches the link again under the key its target decodes
/// to. Each row records the script's result; each escaped row's `plain` field names its
/// decoded counterpart. An escaped row that names a `control` yields a different outcome from its
/// decoded counterpart, and a link that resolves gives both spellings one value. Behind a component
/// that holds a NUL or a surrogate with no bytes, where the prefix walk stops at a link loop, the
/// library's loop reason names the path by the text of its bytes, while the script preserves the
/// original spelling: the test compares the library's loop reason with the decoded row's recorded
/// reason.
#[test]
fn a_link_in_progress_is_keyed_by_the_paths_text_as_spelled() {
    const NAMES: &str = "the spelling of the path a loop names";
    let (mut differing, mut same, mut named_by_bytes) = (0, 0, 0);
    for row in of_case(WALK) {
        let bench = Bench::new();
        placed_before(&bench, row);
        let root = &bench.root.0;
        if row.get("differs").map(plain) != Some(NAMES) {
            resolved_row(row, root);
        }
        if row.get("plain").is_none() {
            continue;
        }
        let decoded = beside_its_plain_spelling(row, "path");
        if let Some(control) = row.get("control") {
            assert_eq!(plain(control), name_of(decoded), "{}", name_of(row));
            differing += 1;
        } else if row.get("differs").map(plain) == Some(NAMES) {
            let path = string(&moved(field(row, "path"), root)).clone();
            let what = plain(field(row, "what"));
            let marker = " does not resolve: ";
            let loops = |row: &Object| {
                let script = plain(field(members(field(row, "expected")), "refusal"));
                let (_, reason) = script
                    .split_once(marker)
                    .expect("a recorded refusal of a path that does not resolve");
                library_reason(row, &at_root(&Text::from(reason), root))
            };
            assert_ne!(loops(row), loops(decoded), "the script names two spellings");
            let refusal = resolved(&path, what).expect_err("the final path loops");
            assert_eq!(refusal.kind(), Kind::Refused, "{}", name_of(row));
            assert_eq!(
                refusal.sentence(),
                &text!(what, " ", path.repr(), marker, loops(decoded)),
                "{}",
                name_of(row)
            );
            named_by_bytes += 1;
        } else if members(field(row, "expected")).get("value").is_some() {
            assert_eq!(field(row, "expected"), field(decoded, "expected"));
            same += 1;
        }
    }
    assert_eq!(
        (differing, same, named_by_bytes),
        (5, 1, 2),
        "the escaped spellings that differ from their plain rows, agree with them, and loop"
    );
    assert_eq!(of_case(WALK).len(), 21);

    let looped = named("a link loop named by a byte off UTF-8");
    let name = string(field(looped, "path"))
        .to_os()
        .expect("an escaped byte is a byte");
    assert!(Path::new(&name).to_str().is_none(), "the name is off UTF-8");
}

/// For evidence behind a link to its parent that the path spells by escapes, the rerun's tree is one
/// directory above the tree of the decoded spelling, so each spelling refuses the output the other
/// admits.
#[test]
fn the_reruns_tree_is_the_path_the_spelled_walk_gives_its_evidence() {
    singles(TREE);
    let mut spelled = 0;
    for row in of_case(TREE) {
        if row.get("plain").is_none() {
            continue;
        }
        spelled += 1;
        let decoded = beside_its_plain_spelling(row, "file");
        assert_ne!(field(row, "trees"), field(decoded, "trees"));
        assert_eq!(
            admitted(row),
            [("file/out.json", false), ("F/file/out.json", true)]
        );
        assert_eq!(
            admitted(decoded),
            [("file/out.json", true), ("F/file/out.json", false)]
        );
    }
    assert_eq!(spelled, 1, "one escaped spelling beside its plain row");
}

/// The path names `held` through `k`, a link to its own directory, followed by `steps + 1` parent
/// steps, so the kernel, which follows `k`, ends in the directory of the regular file. The directory
/// of `k` stands deeper than `PATH_MAX` bytes below the root, so the walk's status call on `k`
/// fails, the walk takes `k` as a plain name, and the same parent steps leave it one directory
/// lower. A link loop named `held` in that directory makes the read a fault with its digest in
/// `seen` and `opened` empty; the control is the same read ahead of the loop.
#[test]
fn a_file_read_whose_path_then_does_not_resolve_is_a_fault_with_its_digest_seen() {
    let row = named("a rehearsal record");
    let recorded = field(
        members(field(members(field(row, "expected")), "value")),
        "record_sha256",
    );
    let bench = Bench::new();
    let limit = usize::try_from(libc::PATH_MAX).expect("PATH_MAX is a count of bytes");
    let (long, step) = ("l".repeat(200), "a".repeat(100));
    folder(&bench.at(&long));
    symlink(&long, bench.at("s")).expect("the short link is made");
    make(&bench.at(&long).join("held"), "file", field(row, "data"));
    let mut deep = bench.at("s");
    let width = step.len() + 1;
    let room = (limit + 2 - long.len())
        .checked_sub(deep.as_os_str().len())
        .expect("the scratch root leaves room below PATH_MAX");
    let (steps, pad) = (room / width, room % width + 1);
    assert!(steps > 0, "the scratch root leaves room for a step");
    for _ in 0..steps {
        deep.push(&step);
        folder(&deep);
    }
    deep.push("p".repeat(pad));
    folder(&deep);
    assert_eq!(
        deep.as_os_str().len() + long.len() - 1,
        limit + 3,
        "the deepest directory's resolved path is longer than a status call takes"
    );
    symlink(".", deep.join("k")).expect("the link to its own directory is made");
    let mut path = deep.join("k");
    for _ in 0..=steps {
        path.push("..");
    }
    path.push("held");
    assert!(
        path.as_os_str().len() < limit,
        "the path the read opens is shorter than PATH_MAX"
    );
    let path = Text::from_os(path.as_os_str());
    let walked = bench.at(&long).join(&step).join("held");
    let mut control = bench.adapters();
    control
        .rehearsal(&path)
        .expect("the walk's path names no entry");
    assert_eq!(control.seen().get_text(&path), Some(recorded));
    assert_eq!(
        control.opened().iter().collect::<Vec<_>>(),
        [walked.as_os_str()]
    );
    symlink("held", &walked).expect("the loop is made");
    let mut adapters = bench.adapters();
    let fault = adapters
        .rehearsal(&path)
        .expect_err("the walk's path is a link loop");
    assert_eq!(fault.kind(), Kind::Fault, "{fault}");
    assert_eq!(
        fault.sentence(),
        &text!(
            "rehearsal record ",
            path.repr(),
            " was read and does not resolve: symlink loop from ",
            walked
        )
    );
    assert_eq!(
        adapters
            .seen()
            .iter()
            .map(|(path, digest)| (path.clone(), digest.clone()))
            .collect::<Vec<_>>(),
        [(path, recorded.clone())]
    );
    assert!(adapters.opened().is_empty());
}

/// `renamed` writes the caller's spelling of a path into a fault as into a refusal and keeps the
/// kind. `read_open` reports a fault for the descriptor the case creates for writing alone, whose
/// read the kernel refuses; the control is the recorded read of a file under the same name.
#[test]
fn a_fault_of_a_read_under_escaped_bytes_names_the_path_as_its_caller_wrote_it() {
    let control = named("a run record read through a link named by escaped bytes");
    single(control);
    let bench = Bench::new();
    let file = string(field(control, "file"));
    let name = bench
        .root
        .0
        .join(file.to_os().expect("a placed file's name is bytes"));
    let path = text!(Text::from_os(bench.root.0.as_os_str()), "/", file);
    let decoded = Text::from_os(name.as_os_str());
    assert_ne!(path, decoded, "the caller's spelling escapes bytes");
    let unread = File::options()
        .write(true)
        .create_new(true)
        .open(&name)
        .expect("the file is made for writing alone");
    unread.write_all_at(b"{}", 0).expect("the file is written");
    let fault = read_open(unread, &name, Form::Text, &Text::from(RUN_RECORD), None)
        .expect_err("a descriptor opened for writing refuses its read");
    assert_eq!(fault.kind(), Kind::Fault, "{fault}");
    let lead = format!("{RUN_RECORD} {}", decoded.repr());
    let sentence = fault.sentence().to_str().expect("the fault is UTF-8");
    let rest = sentence
        .strip_prefix(lead.as_str())
        .expect("the fault opens with the decoded path");
    assert!(rest.starts_with(" cannot be read: "), "{fault}");
    let (lead, named) = (Text::from(lead), text!(RUN_RECORD, " ", path.repr()));
    let written = renamed(fault.clone(), &lead, &named);
    assert_eq!(written.kind(), Kind::Fault, "{written}");
    assert_eq!(written.sentence(), &text!(named, rest));
    let refused = renamed(Refusal::refused(fault.sentence().clone()), &lead, &named);
    assert_eq!(refused.kind(), Kind::Refused, "{refused}");
    assert_eq!(refused.sentence(), written.sentence());
}

/// A refusal of a read takes the path as the caller gave it. Where the allocator refuses the room
/// to write the path again, the refusal returns as it came: `as_given` behind the refused request
/// for the read's own name, `renamed` behind the refused request for the new sentence.
#[test]
fn a_refusal_of_a_read_stands_as_it_came_where_its_new_name_finds_no_room() {
    let worded = || {
        Refusal::fault(Text::from(
            "run record 'a' cannot be read: the bytes do not fit in memory",
        ))
    };
    let (lead, named) = (Text::from("run record 'a'"), Text::from("run record 'b'"));
    assert_eq!(
        as_given(worded(), "run record", OsStr::new("a"), &named),
        Refusal::fault(Text::from(
            "run record 'b' cannot be read: the bytes do not fit in memory"
        ))
    );
    let (first, second) = (worded(), worded());
    let (kept, asks) = crate::heap::limited(0, || {
        crate::heap::refusals(|| {
            [
                as_given(first, "run record", OsStr::new("a"), &named),
                renamed(second, &lead, &named),
            ]
        })
    });
    assert_eq!(kept, [worded(), worded()]);
    assert_eq!(asks, 2, "requests the limit refused");
}

/// A read whose bytes find no room keeps its mark under the path as its caller gave it. The
/// record's name is `é`, which the caller spells as the surrogates U+DCC3 U+DCA9, so the reader's
/// sentence and the caller's spell the path differently and the sentence is written again. The
/// limit refuses the room for the file's bytes and grants the sentences: the adapters' refusal is
/// a fault under the caller's spelling that answers for the refused reservation, and `unread`
/// keeps it that fault under the runbook's name. A fault written again as a plain one would answer
/// for no reservation, and `unread` would give it the refused kind.
#[test]
fn a_fault_of_a_refused_reservation_keeps_its_mark_under_the_path_as_given() {
    const WORDS: usize = 1 << 14;
    let bench = Bench::new();
    fs::write(bench.at("é.json"), vec![b' '; 2 * WORDS]).expect("the record is written");
    let escapes = Text::from_code_points([0xdcc3, 0xdca9]).expect("two code points of a text");
    let decoded = bench.text("é.json");
    let given = decoded.replace(&Text::from("é"), &escapes);
    assert_eq!(given.to_os(), decoded.to_os());
    let mut adapters = bench.adapters();
    let refusal = crate::heap::limited(WORDS, || adapters.rehearsal(&given));
    let refusal = refusal.expect_err("the bytes find no room");
    let spelled = given.repr();
    assert!(spelled.ends_with("/\\udcc3\\udca9.json'"), "{spelled}");
    let sentence =
        format!("rehearsal record {spelled} cannot be read: the bytes do not fit in memory");
    assert_eq!(
        (refusal.kind(), refusal.found_no_room(), refusal.to_string()),
        (Kind::Fault, true, sentence.clone())
    );
    let unread = crate::readiness::receipt::unread(&Text::from("RB-hold-device"), refusal);
    assert_eq!(
        (unread.kind(), unread.found_no_room(), unread.to_string()),
        (
            Kind::Fault,
            true,
            format!(
                "the rehearsal record supplied for runbook RB-hold-device does not read: \
                 {sentence}"
            )
        )
    );
}

#[test]
fn an_absent_output_is_evidence_when_named_or_read_before_its_removal() {
    let row = named("a rehearsal record");
    let bench = Bench::new();
    let output = bench.text("gone.json");
    let evidence = text!("--output ", output.repr(), " names evidence this run read");
    let refused = |found: Result<(), Refusal>| {
        let refusal = found.expect_err("the absent output is evidence");
        assert_eq!(refusal.sentence(), &evidence);
    };
    let mut adapters = bench.adapters();
    guard_output(&output, &adapters, &[]).expect("an absent output no judge names");
    refused(guard_output(&output, &adapters, &[bench.at("gone.json")]));
    make(&bench.at("gone.json"), "file", field(row, "data"));
    adapters.rehearsal(&output).expect("the record is read");
    fs::remove_file(bench.at("gone.json")).expect("the record is removed");
    refused(guard_output(&output, &adapters, &[]));
    guard_output(&output, &bench.adapters(), &[]).expect("fresh adapters read nothing");
}

#[test]
fn a_record_nested_past_the_interpreters_recursion_is_read_within_the_parsers_bound() {
    for row in of_case(NESTED) {
        let name = name_of(row);
        if !name.ends_with("nested a thousand deep") {
            single(row);
            continue;
        }
        let script = plain(field(members(field(row, "expected")), "refusal"));
        assert!(
            script.contains(" is not JSON: maximum recursion depth"),
            "{name}: {script}"
        );
        controlled(row);
        let bench = Bench::new();
        let root = &bench.root.0;
        let file = plain(field(row, "file"));
        make(&bench.at(file), "file", field(row, "data"));
        let mut adapters = bench.adapters();
        let found = call(&mut adapters, plain(field(row, "call")), &bench.text(file))
            .unwrap_or_else(|refusal| panic!("{name}: the library reads 1,000 levels: {refusal}"));
        let seen = moved(field(row, "seen"), root);
        assert_eq!(Value::Object(adapters.seen().clone()), seen, "{name}: seen");
        let digest = members(&seen)
            .iter()
            .map(|(_, digest)| digest.clone())
            .next()
            .expect("the read is seen");
        let expected = if plain(field(row, "call")) == "gameday" {
            let levels = 999;
            let written = format!(
                "{{\"id\": \"GD-9\", \"a\": {}{}}}",
                "[".repeat(levels),
                "]".repeat(levels)
            );
            assert_eq!(
                bytes_of_hex(field(row, "data")),
                written.as_bytes(),
                "{name}: the row's bytes are an object over {levels} lists"
            );
            let mut lists = Value::Array(Vec::new());
            for _ in 1..levels {
                lists = Value::Array(vec![lists]);
            }
            let record = object([("id", Value::String(Text::from("GD-9"))), ("a", lists)]);
            object([
                ("record", record),
                (
                    "identity",
                    object([("record_sha256", digest), ("date", Value::Null)]),
                ),
            ])
        } else {
            let ten = named(plain(field(row, "control")));
            let value = members(field(members(field(ten, "expected")), "value"));
            let mut receipt = members(field(value, "receipt")).clone();
            receipt.insert("campaign_sha256", digest.clone());
            let receipt = Value::Object(receipt);
            let identity = object([
                ("campaign_sha256", digest),
                (
                    "receipt_sha256",
                    Value::String(Text::from(canonical(&receipt).as_str())),
                ),
            ]);
            object([("receipt", receipt), ("identity", identity)])
        };
        assert_eq!(found, expected, "{name}");
        assert_eq!(
            sorted(adapters.opened()),
            moved(field(row, "opened"), root),
            "{name}"
        );
        assert!(adapters.trees().is_empty(), "{name}");
    }
}

fn said(
    words: &'static str,
) -> impl Fn(&Value, &Text, &Value, &[Value], &Text, &Text) -> Result<Vec<Text>, Text> {
    move |_, _, _, _, _, _| Err(Text::from(words))
}

/// The test distinguishes the lanes by their error texts because each closure returned by `said`
/// captures its `words` argument.
#[test]
fn the_getters_return_what_the_adapters_were_built_over() {
    let (bench, other) = (Bench::new(), Bench::new());
    let (first, second) = (said("the first lane"), said("the second lane"));
    let adapters = Adapters::new(
        &bench.ctx,
        &first,
        &bench.owning,
        HIT_GATE,
        &bench.command,
        &bench.target,
        &bench.environ,
    );
    let crossed = Adapters::new(
        &other.ctx,
        &second,
        &other.owning,
        HIT_GATE,
        &bench.command,
        &bench.target,
        &bench.environ,
    );
    let answer = |adapters: &Adapters<'_>| {
        let (null, word) = (Value::Null, Text::new());
        (adapters.lane())(&null, &word, &null, &[], &word, &word)
    };
    assert!(std::ptr::eq(adapters.ctx(), &bench.ctx));
    assert!(std::ptr::eq(adapters.owning(), &bench.owning));
    assert_eq!(answer(&adapters), Err(Text::from("the first lane")));
    assert!(std::ptr::eq(crossed.ctx(), &other.ctx));
    assert!(std::ptr::eq(crossed.owning(), &other.owning));
    assert_eq!(answer(&crossed), Err(Text::from("the second lane")));
    assert_eq!(crossed.ctx().context.root, other.root.0);
}

#[test]
fn the_path_behind_a_link_loop_is_normalized_under_the_root_the_walk_gives() {
    for row in of_case(FOLD) {
        let bench = Bench::new();
        placed_before(&bench, row);
        resolved_row(row, &bench.root.0);
    }
    let value = |name: &str| plain(field(members(field(named(name), "expected")), "value"));
    for (name, expected) in [
        (
            "a walk that a link loop ends at the root, ahead of a NUL that a parent step removes",
            "/",
        ),
        (
            "a walk that a link loop ends at the root of two slashes, ahead of a NUL that a parent step removes",
            "//",
        ),
        (
            "a walk that a link loop ends under two slashes, ahead of a NUL that a parent step removes",
            "/{root}/two/out",
        ),
        (
            "a walk that a link loop ends under three slashes, ahead of a NUL that a parent step removes",
            "{root}/three/out",
        ),
    ] {
        assert_eq!(value(name), expected, "{name}");
    }
}

#[test]
fn evidence_records_the_file_its_path_resolves_to() {
    singles(EVIDENCE);
    let row = named("evidence named through a link to a file");
    let bench = Bench::new();
    placed_before(&bench, row);
    symlink(
        plain(field(row, "data")),
        bench.at(plain(field(row, "file"))),
    )
    .expect("the link");
    let target = bench.text("ev-target.json");
    let mut adapters = bench.adapters();
    let unrecorded = guard_output(&target, &adapters, &[]).map(|()| Value::Null);
    assert_eq!(outcome(unrecorded), names_an_entry(&target));
    let file = adapters
        .evidence(&bench.text("ev-link.json"), "acceptance evidence file")
        .expect("the link resolves");
    let expected = bench.at("ev-target.json");
    assert_eq!(file.as_os_str(), expected.as_os_str());
    assert_eq!(
        adapters.opened().iter().collect::<Vec<_>>(),
        [expected.as_os_str()]
    );
    let recorded = guard_output(&target, &adapters, &[]).map(|()| Value::Null);
    assert_eq!(outcome(recorded), names_evidence(&target));
}

#[test]
fn a_named_or_a_pinned_path_is_held_to_the_exact_bytes_it_resolves_to() {
    let mut pairs = 0;
    for row in of_case(NAMED) {
        let name = name_of(row);
        let mut bench = Bench::new();
        placed_before(&bench, row);
        if let Value::String(pinned) = field(row, "pinned") {
            bench.ctx.context.root = bench.at(pinned.to_str().expect("a directory's name"));
        }
        let paths: Vec<PathBuf> = items(field(row, "named"))
            .iter()
            .map(|path| {
                let path = string(path).to_os().expect("a named path is bytes");
                bench.root.0.join(path)
            })
            .collect();
        let adapters = bench.adapters();
        guarded_with(&bench, &adapters, row, &paths);
        assert!(adapters.opened().is_empty() && adapters.trees().is_empty());
        let admitted: Vec<bool> = admitted(row)
            .iter()
            .map(|(_, admitted)| *admitted)
            .collect();
        assert!(admitted.contains(&false), "{name}: a refused output");
        assert_eq!(admitted.last(), Some(&true), "{name}: the control");
        if let Some(beside) = row.get("beside") {
            let one_slash = named(plain(beside));
            assert!(one_slash.get("beside").is_none(), "{name}");
            assert_eq!(
                (admitted[0], self::admitted(one_slash)[0].1),
                (true, false),
                "{name}: the output under one slash"
            );
            pairs += 1;
        }
    }
    assert_eq!(pairs, 2, "a named path and a pinned path");
}

#[test]
fn a_failed_walk_of_the_prefix_ahead_of_an_unwalkable_component_is_refused_with_its_error() {
    crate::paths::tests::on_main_thread_stack(|| {
        let bench = Bench::new();
        for at in 0..=paths::DEPTH {
            symlink(format!("l{}", at + 1), bench.at(&format!("l{at}"))).expect("the link is made");
        }
        let refused = |link: &str| {
            let path = text!(bench.text(link), "/bad\0");
            let refusal = resolved(&path, "lane evidence").expect_err("a path with a NUL");
            assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
            let lead = text!("lane evidence ", path.repr(), " does not resolve: ");
            (refusal.sentence().clone(), lead)
        };
        let (nested, lead) = refused("l0");
        let last = bench.at(&format!("l{}", paths::DEPTH));
        let reason = text!("links nest more than ", paths::DEPTH, " deep at ", last);
        assert_eq!(nested, text!(lead, reason));
        let (whole, lead) = refused("l1");
        assert_eq!(whole, text!(lead, "embedded null byte"));
    });
}
