use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::command;
use crate::genmc::identity::tests::{
    Ended, Places, RECORDED_SCRIPT, argument, at, bytes, count, denies, edited, ended, environ_of,
    items, members, one_line, overlaid, place, relative, utf8,
};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("derive_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

/// `SYSTEM` lists the recorded link targets outside the row's scratch top that `placed` links to as
/// written.
const SYSTEM: [&str; 2] = ["/dev/null", "/proc/version"];

fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "rows")).iter().map(members)
}

fn row(name: &str) -> &'static Object {
    rows()
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records the row {name}"))
}

/// `files` is the shared top of the document with the row's edits: an edit replaces a file's spec, and
/// `null` removes the file.
fn files(row: &Object) -> Vec<(&Text, &Value)> {
    overlaid(members(at(head(), "top")), members(at(row, "edits")))
}

/// `snapshot` adds each entry under `directory` by its path's bytes, with a file's bytes or the kind of
/// its read's error, a link's target, or a directory's mark.
fn snapshot(directory: &Path, found: &mut Vec<(Vec<u8>, String)>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| entry.expect("the directory lists").path())
        .collect();
    entries.sort_unstable();
    for path in entries {
        let kind = fs::symlink_metadata(&path).expect("the entry has a status");
        let shown = if kind.is_symlink() {
            format!("link {:?}", fs::read_link(&path).expect("the link reads"))
        } else if kind.is_dir() {
            snapshot(&path, found);
            "directory".to_owned()
        } else {
            format!("file {:?}", fs::read(&path).map_err(|error| error.kind()))
        };
        found.push((path.into_os_string().into_vec(), shown));
    }
}

/// `Run` is the entry's end on a row, whether the row's probe file stands after it, and whether the top
/// holds every entry it held ahead of the call, each as it stood.
struct Run {
    ended: Ended,
    probed: bool,
    kept: bool,
    places: Places,
    _scratch: Scratch,
}

/// `placed` makes a scratch top with the row's files and returns `None` where a mode-0 file of the row
/// opens under this process's credentials.
fn placed(row: &Object, parent: Option<&Path>) -> Option<(Scratch, PathBuf, Places)> {
    let scratch = parent.map_or_else(
        || Scratch::new("genmc-derive"),
        |parent| Scratch::under(parent, "genmc-derive"),
    );
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let places = Places::new(&top);
    let mut denied = true;
    for (name, spec) in files(row) {
        let name = PathBuf::from(name.to_os().expect("a file name stands for bytes"));
        let path = top.join(relative(&name).expect("a recorded file name is relative"));
        let system = match spec {
            Value::Object(form) => form
                .get("link")
                .map(utf8)
                .filter(|link| SYSTEM.contains(link)),
            _ => None,
        };
        match system {
            Some(target) => {
                let parent = path.parent().expect("a placed file has a parent");
                DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(parent)
                    .expect("the parents are made");
                symlink(target, &path).expect("the link is made");
            }
            None => place(&path, spec, &places),
        }
        denied &= denies(&path, spec);
    }
    denied.then_some((scratch, top, places))
}

fn entered(
    row: &Object,
    parent: Option<&Path>,
    args: &[Value],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Option<Run> {
    let (scratch, top, places) = placed(row, parent)?;
    let mut before = Vec::new();
    snapshot(&top, &mut before);
    let args: Vec<OsString> = args
        .iter()
        .map(|arg| OsString::from_vec(argument(arg, &places)))
        .collect();
    let exit = command(&top, &args, &environ_of(row, &places), out, err);
    let probe = top.join("started");
    let probed = probe.exists();
    if probed {
        fs::remove_file(&probe).expect("the probe is removed");
    }
    let mut after = Vec::new();
    snapshot(&top, &mut after);
    Some(Run {
        ended: Ended {
            exit,
            stdout: Vec::new(),
            stderr: Vec::new(),
        },
        probed,
        kept: before == after,
        places,
        _scratch: scratch,
    })
}

fn streamed(row: &Object, parent: Option<&Path>) -> Option<Run> {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut run = entered(
        row,
        parent,
        items(at(row, "args")),
        &mut stdout,
        &mut stderr,
    )?;
    run.ended.stdout = stdout;
    run.ended.stderr = stderr;
    Some(run)
}

/// `digested` replaces each `{sha256 <path>}` of `text` with the SHA-256 digest of the file that
/// `top.join(<path>)` names.
fn digested(text: &[u8], top: &Path) -> Vec<u8> {
    let marker = b"{sha256 ";
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest
        .windows(marker.len())
        .position(|window| window == marker)
    {
        out.extend_from_slice(&rest[..start]);
        let named = &rest[start + marker.len()..];
        let end = named
            .iter()
            .position(|&byte| byte == b'}')
            .expect("a digest's placeholder ends in a brace");
        let path = top.join(std::ffi::OsStr::from_bytes(&named[..end]));
        let bytes = fs::read(path).expect("the digested file reads");
        out.extend_from_slice(hexdigest(&bytes).as_bytes());
        rest = &named[end + 1..];
    }
    out.extend_from_slice(rest);
    out
}

fn recorded(outcome: &Object, places: &Places) -> Ended {
    let ended = ended(outcome, places);
    let stdout = at(outcome, "stdout");
    let array = matches!(stdout, Value::String(text) if text.to_str().is_some_and(|text| text.starts_with('[')));
    let stdout = if array {
        bytes(stdout, places, true)
    } else {
        ended.stdout
    };
    Ended {
        exit: ended.exit,
        stdout: digested(&stdout, places.top()),
        stderr: ended.stderr,
    }
}

fn blank(reason: Option<&mut Value>, kept: &str) -> Option<()> {
    if let Some(Value::String(text)) = reason {
        if !text.to_str()?.starts_with(kept) {
            return None;
        }
        *text = Text::from("");
    }
    Some(())
}

/// `blanked` sets each reason of a derived pair that starts with `kept` to the empty text: the report's
/// `reason` and the receipt's `detail` and `selection.reason`. It returns `None` where a reason that is
/// text starts otherwise.
fn blanked(stdout: &[u8], kept: &str) -> Option<Vec<u8>> {
    if stdout.is_empty() {
        return Some(Vec::new());
    }
    let mut pair = json::parse_unique(std::str::from_utf8(stdout).ok()?).ok()?;
    let mut written = json::line_sorted(&pair).into_bytes();
    written.push(b'\n');
    if written != stdout {
        return None;
    }
    let Value::Object(halves) = &mut pair else {
        return None;
    };
    let Some(Value::Object(report)) = halves.get_mut("report") else {
        return None;
    };
    blank(report.get_mut("reason"), kept)?;
    let Some(Value::Object(receipt)) = halves.get_mut("receipt") else {
        return None;
    };
    blank(receipt.get_mut("detail"), kept)?;
    let Some(Value::Object(selection)) = receipt.get_mut("selection") else {
        return None;
    };
    blank(selection.get_mut("reason"), kept)?;
    let mut line = json::line_sorted(&pair).into_bytes();
    line.push(b'\n');
    Some(line)
}

/// `served` is the end the entry gives for a row whose script side refuses `derive` as an unknown word:
/// the recorded usage block with the entry's name and seven words, and the row's `words` behind the
/// entry's error prefix, exit 2.
fn served(row: &Object, recorded: &Ended) -> Ended {
    let prefix = b"\njudge-genmc.py: error: ";
    let cut = recorded
        .stderr
        .windows(prefix.len())
        .position(|window| window == prefix)
        .expect("a usage fault holds the script's error prefix")
        + 1;
    let mut stderr = edited(&recorded.stderr[..cut]);
    stderr.extend_from_slice(b"judge-genmc: error: ");
    stderr.extend_from_slice(utf8(at(row, "words")).as_bytes());
    stderr.push(b'\n');
    Ended {
        exit: 2,
        stdout: Vec::new(),
        stderr,
    }
}

fn stated(row: &Object, places: &Places) -> Ended {
    let stated = members(at(row, "entry"));
    Ended {
        exit: u8::try_from(count(at(stated, "exit"))).expect("an exit fits a u8"),
        stdout: argument(at(stated, "stdout"), places),
        stderr: argument(at(stated, "stderr"), places),
    }
}

/// `holds` compares the entry's end with the row's recorded end outside the row's stated difference,
/// and its standard error with the row's `line` where the row holds one.
fn holds(row: &Object, run: &Run) -> bool {
    let places = &run.places;
    let entry = &run.ended;
    let recorded = recorded(row, places);
    let kept = || {
        String::from_utf8(places.expand(utf8(at(row, "kept")).as_bytes(), false)).expect("UTF-8")
    };
    let held = match row.get("differs").map(utf8) {
        None => *entry == recorded,
        Some("d") => *entry == served(row, &recorded) && *entry != recorded,
        Some("w") => {
            let kept = kept();
            let line = format!("judge-genmc: {kept}");
            let streams = |ended: &Ended| {
                let stderr = ended.stderr.is_empty() || one_line(&ended.stderr, line.as_bytes());
                stderr.then(|| {
                    (
                        ended.exit,
                        ended.stderr.is_empty(),
                        blanked(&ended.stdout, &kept),
                    )
                })
            };
            let one = streams(entry);
            one.as_ref().is_some_and(|(_, _, stdout)| stdout.is_some()) && one == streams(&recorded)
        }
        Some("o") => {
            let kept = kept();
            entry.exit == recorded.exit
                && entry.stdout == recorded.stdout
                && recorded.stderr.starts_with(b"judge-genmc: [Errno ")
                && one_line(&entry.stderr, kept.as_bytes())
                && entry.stderr != recorded.stderr
        }
        Some("n" | "l") => *entry == stated(row, places) && *entry != recorded,
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    let line = row
        .get("line")
        .is_none_or(|line| entry.stderr == places.expand(utf8(line).as_bytes(), false));
    held && line
}

fn is_pair(stdout: &[u8]) -> bool {
    let Some(line) = std::str::from_utf8(stdout)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
    else {
        return false;
    };
    let Ok(Value::Object(pair)) = json::parse_unique(line) else {
        return false;
    };
    let keys: Vec<&Text> = pair.iter().map(|(key, _)| key).collect();
    !line.contains('\n') && keys == [&Text::from("receipt"), &Text::from("report")]
}

/// For each row of `case` that `streamed` runs, `replayed` checks the end against the row, compares
/// `run.probed` with the row's `probed` where present, and requires `run.kept`.
fn replayed(case: &str) {
    let named: Vec<&Object> = rows().filter(|row| utf8(at(row, "case")) == case).collect();
    assert!(!named.is_empty(), "the document records rows of {case}");
    let mut failed = Vec::new();
    for row in named {
        let name = utf8(at(row, "name"));
        let Some(run) = streamed(row, None) else {
            assert!(
                crate::ownership::real_uid() == 0,
                "the row {name} binds no planted mode outside root"
            );
            println!("the row {name} is not replayed: its planted modes do not bind this process");
            continue;
        };
        let probed = row
            .get("probed")
            .is_none_or(|probed| matches!(probed, Value::Bool(probed) if *probed == run.probed));
        let paired =
            run.ended.exit != 0 || utf8(at(members(at(row, "call")), "function")) != "derive";
        if !(holds(row, &run) && probed && run.kept && (paired || is_pair(&run.ended.stdout))) {
            let shown = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            failed.push(format!(
                "{name}: exit {} probed {} kept {}\nstdout {}\nstderr {}",
                run.ended.exit,
                run.probed,
                run.kept,
                shown(&run.ended.stdout),
                shown(&run.ended.stderr)
            ));
        }
    }
    assert!(
        failed.is_empty(),
        "{} rows fail:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn another_command_environment_or_case_set_is_refused_away_from_the_host() {
    replayed("test_another_command_environment_or_case_set_is_refused");
}

#[test]
fn pins_that_contradict_the_identity_are_refused_away_from_the_host() {
    replayed("test_pins_that_contradict_the_identity_are_refused_on_and_off_the_host");
}

#[test]
fn the_arms_hold_every_composed_row() {
    replayed("composed");
}

fn texts(words: &[&str]) -> Vec<Value> {
    words
        .iter()
        .map(|word| Value::String((*word).into()))
        .collect()
}

#[test]
fn a_judgment_away_from_the_host_starts_no_child_where_the_host_judgment_starts_one() {
    let row = row("credited-without-the-toolchain");
    let away = streamed(row, None).expect("the row places no planted mode");
    assert_eq!((away.ended.exit, away.probed, away.kept), (0, false, true));
    let judge = texts(&[
        "judge",
        "--profile",
        "pr",
        "--toolchain",
        "{top}/toolchain",
        "--evidence",
        "{top}/evidence",
        "--revision",
        "0000000000000000000000000000000000000000",
    ]);
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let host = entered(row, None, &judge, &mut stdout, &mut stderr)
        .expect("the row places no planted mode");
    assert!(host.probed, "the host's judgment starts the stand-in");
    assert!(!host.kept, "the host's judgment writes its report");
    assert_eq!(host.ended.exit, 2);
    assert_eq!(
        String::from_utf8_lossy(&stderr),
        "judge-genmc: the genmc binary changed since the recipe built it\n"
    );
}

/// While its buffer is empty, `Half` stores the first `bytes.len() / 2` bytes; once its buffer holds a
/// byte, `Half::write` returns `Ok(0)`.
struct Half(Vec<u8>);

impl Write for Half {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if !self.0.is_empty() {
            return Ok(0);
        }
        let taken = bytes.len() / 2;
        self.0.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A failed or short write of the derived pair, the largest document the entry prints, ends `derive` with
/// 120 and one line naming standard output.
#[test]
fn a_failed_or_short_write_of_the_pair_ends_derive_with_120() {
    let row = row("credited");
    for (out, words) in [
        (
            &mut super::tests::Refusing as &mut dyn Write,
            "the stream is closed",
        ),
        (
            &mut super::tests::Short as &mut dyn Write,
            "failed to write whole buffer",
        ),
        (
            &mut Half(Vec::new()) as &mut dyn Write,
            "failed to write whole buffer",
        ),
    ] {
        let mut stderr = Vec::new();
        let run =
            entered(row, None, items(at(row, "args")), out, &mut stderr).expect("no planted mode");
        assert_eq!(run.ended.exit, 120);
        assert_eq!(
            String::from_utf8_lossy(&stderr),
            format!("judge-genmc: standard output: {words}\n")
        );
    }
}

/// `CENSUS` gives the count of rows of each stated difference; `-` counts the rows with none.
const CENSUS: [(&str, usize); 6] = [("-", 42), ("d", 5), ("l", 1), ("n", 1), ("o", 3), ("w", 5)];

#[test]
fn the_document_names_its_recording_and_each_row_its_case_and_defect() {
    let head = head();
    let keys: Vec<&str> = head
        .iter()
        .map(|(key, _)| key.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(
        keys,
        [
            "commit", "release", "locale", "scripts", "run", "command", "top", "differs"
        ]
    );
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    assert_eq!(utf8(at(head, "locale")), "en_US.UTF-8");
    for (name, value) in members(at(head, "run")).iter() {
        assert!(
            matches!(value, Value::Null),
            "{name:?} is unset in the recording"
        );
    }
    assert_eq!(members(at(head, "run")).iter().count(), 3);
    let command = utf8(at(head, "command"));
    assert!(command.contains("host=False") && command.contains("--no-replace-objects"));
    let differs = members(at(head, "differs"));
    let mut names: Vec<&str> = Vec::new();
    let mut letters = std::collections::BTreeMap::new();
    for row in rows() {
        for key in ["case", "defect", "name", "args", "env", "call", "edits"] {
            assert!(row.get(key).is_some(), "each row names its {key}");
        }
        let letter = row.get("differs").map_or("-", utf8);
        assert!(letter == "-" || differs.get(letter).is_some(), "{letter}");
        *letters.entry(letter).or_insert(0) += 1;
        names.push(utf8(at(row, "name")));
    }
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "each row has a name of its own");
    assert_eq!(letters.into_iter().collect::<Vec<_>>(), CENSUS);
}

/// The recorded rows stand for the script whose blob the document's head names, [`RECORDED_SCRIPT`] for
/// `scripts/judge-genmc.py`, while each other file the recorder loaded matches its Git blob id in the
/// working tree; a change to one of those files requires the recorder to make the rows again.
#[test]
fn the_document_names_the_blob_of_each_file_as_the_tree_holds_it() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scripts = members(at(head(), "scripts"));
    assert_eq!(scripts.iter().count(), 2);
    assert_eq!(utf8(at(scripts, "scripts/judge-genmc.py")), RECORDED_SCRIPT);
    for (name, recorded) in scripts.iter() {
        let name = name.to_str().expect("a file name is UTF-8");
        if name == "scripts/judge-genmc.py" {
            continue;
        }
        let bytes = fs::read(top.join(name)).expect("the file reads");
        assert_eq!(
            crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes),
            utf8(recorded),
            "{name} differs from the blob the recorded rows name; record them again"
        );
    }
}

#[test]
fn each_python_case_of_the_document_has_its_rust_case() {
    let mut cases: Vec<&str> = rows().map(|row| utf8(at(row, "case"))).collect();
    cases.sort_unstable();
    cases.dedup();
    let source: String = include_str!("derive_tests.rs").split_whitespace().collect();
    for case in cases {
        let call = format!("replayed(\"{case}\"");
        assert_eq!(source.matches(&call).count(), 1, "{case}");
    }
}

#[test]
fn each_derived_pair_the_document_records_is_one_object_of_two_keys_and_one_line_feed() {
    let pairs: Vec<&Object> = rows()
        .filter(|row| utf8(at(members(at(row, "call")), "function")) == "derive")
        .filter(|row| !utf8(at(row, "stdout")).is_empty())
        .collect();
    for row in &pairs {
        assert!(
            is_pair(utf8(at(row, "stdout")).as_bytes()),
            "{}",
            utf8(at(row, "name"))
        );
    }
    assert_eq!(pairs.len(), 33);
}

#[test]
fn rows_replay_under_a_top_whose_path_needs_quoting() {
    let scratch = Scratch::new("genmc-derive-quoted");
    let parent = scratch.0.join("a b'\"\\\u{e9}");
    DirBuilder::new()
        .mode(0o700)
        .create(&parent)
        .expect("the parent is made");
    for name in ["credited", "declared"] {
        let row = row(name);
        let run = streamed(row, Some(&parent)).expect("the row places no planted mode");
        assert!(holds(row, &run) && run.kept, "{name}: {:?}", run.ended);
    }
}
