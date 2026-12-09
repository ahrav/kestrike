//! A case asserts the whole sentence of a row of `tree_recorded.json`, with `<tree>` standing for
//! `what` and `<error>` for the row's `reason`, on an arrangement it builds in a scratch directory of
//! its own with each mode set by the case. The device case walks the host's `/dev` for `/dev/null`, the
//! empty-root cases walk the working directory through a listing of their own, the recorded-file case
//! reads the file alone, and the NUL case asserts the library's own sentence beside the row's `raised`.

use std::cell::{Cell, RefCell};
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{Names, TREE_DEPTH, TREE_ENTRIES, bounded, plain_tree, system, walk};
use crate::genmc::case::tests::socket_at;
use crate::hit_gate::run_support::as_object as object;
use crate::hit_gate::{Kind, READ_LIMIT, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::{Text, text};

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("tree_recorded.json")).expect("the recorded file is JSON")
});

fn row(name: &str) -> &'static Object {
    crate::hit_gate::test_support::replay_support::used("tree", name);
    let rows = object(&RECORDED).get("rows").expect("the file holds rows");
    object(
        object(rows)
            .get(name)
            .unwrap_or_else(|| panic!("the row {name} is recorded")),
    )
}

fn string(row: &Object, key: &str) -> Option<String> {
    match row.get(key)? {
        Value::String(text) => Some(text.to_string()),
        Value::Null => None,
        other => panic!("{key} is a string or null, not {other:?}"),
    }
}

/// The sentence of the row `name` behind its leading `<tree>`, with `<error>` replaced by the row's
/// `reason`, or `None` where the script accepted the tree.
fn recorded_tail(name: &str) -> Option<String> {
    let row = row(name);
    assert!(
        row.get("sentence").is_some(),
        "the row {name} records a sentence"
    );
    let sentence = string(row, "sentence")?;
    let tail = sentence
        .strip_prefix("<tree>")
        .unwrap_or_else(|| panic!("the row {name} starts with <tree>"));
    Some(match string(row, "reason") {
        Some(reason) => tail.replace("<error>", &reason),
        None => tail.to_owned(),
    })
}

fn expected(name: &str, what: &Text) -> Option<String> {
    recorded_tail(name).map(|tail| format!("{what}{tail}"))
}

/// `what` as a caller of the walk writes it for the evidence directory `root`.
fn what(root: &Path) -> Text {
    text!("lane evidence ", Text::from_os(root.as_os_str()).repr())
}

fn sentence(outcome: Result<(), Refusal>) -> Option<String> {
    outcome.err().map(|refusal| {
        assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
        refusal.sentence().to_string()
    })
}

fn judged(name: &str, what: &Text, outcome: Result<(), Refusal>) {
    assert_eq!(sentence(outcome), expected(name, what), "the row {name}");
}

fn judged_with_count(name: &str, what: &Text, seen: &Cell<usize>, outcome: Result<(), Refusal>) {
    judged(name, what, outcome);
    assert_eq!(
        Value::Integer(Integer::from(seen.get())),
        recorded_member(name, "listed"),
        "the row {name}"
    );
}

/// Walks `root` as the public walk does and asserts the recorded outcome of the row `name`.
fn agrees(name: &str, root: &Path) {
    let what = what(root);
    judged(name, &what, plain_tree(root, &what));
}

fn directory(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .expect("the directory is made");
}

fn nest(mut path: PathBuf, levels: usize) {
    for _ in 0..levels {
        path.push("d");
    }
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .expect("the directories are made");
}

fn created(path: &Path) -> File {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made")
}

fn written(path: &Path, bytes: &str) {
    use std::io::Write;
    created(path)
        .write_all(bytes.as_bytes())
        .expect("the file is written");
}

fn sparse(path: &Path, size: u64) {
    crate::hit_gate::test_support::sparse(&created(path), size);
}

fn lane(top: &Path, receipt: bool) -> PathBuf {
    let lane = top.join("lane");
    directory(&lane);
    if receipt {
        written(&lane.join("receipt.json"), "{}");
    }
    lane
}

fn scratch() -> Scratch {
    Scratch::new("hit-gate-tree")
}

fn counted<'l>(
    seen: &'l Cell<usize>,
    inner: impl Fn(&Path) -> io::Result<Names<'static>> + 'l,
) -> impl Fn(&Path) -> io::Result<Names<'l>> + 'l {
    move |path| {
        Ok(Box::new(
            inner(path)?.inspect(move |_| seen.set(seen.get() + 1)),
        ))
    }
}

/// `Removing` yields `names` and deletes the file at `gone` on drop.
struct Removing {
    names: std::vec::IntoIter<io::Result<OsString>>,
    gone: PathBuf,
}

impl Iterator for Removing {
    type Item = io::Result<OsString>;

    fn next(&mut self) -> Option<Self::Item> {
        self.names.next()
    }
}

impl Drop for Removing {
    fn drop(&mut self) {
        let removed = fs::remove_file(&self.gone);
        if !std::thread::panicking() {
            removed.expect("the entry is removed");
        }
    }
}

fn removing(name: &str) -> impl Fn(&Path) -> io::Result<Names<'static>> + '_ {
    move |path| {
        Ok(Box::new(Removing {
            names: system(path)?.collect::<Vec<_>>().into_iter(),
            gone: path.join(name),
        }))
    }
}

fn repeated(count: usize) -> impl Fn(&Path) -> io::Result<Names<'static>> {
    move |_| {
        Ok(Box::new(
            std::iter::repeat_with(|| Ok(OsString::from("receipt.json"))).take(count),
        ))
    }
}

fn sorted(path: &Path) -> io::Result<Names<'static>> {
    let mut names = system(path)?.collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(Box::new(names.into_iter().map(Ok)))
}

fn reversed(path: &Path) -> io::Result<Names<'static>> {
    let mut names = sorted(path)?.collect::<io::Result<Vec<_>>>()?;
    names.reverse();
    Ok(Box::new(names.into_iter().map(Ok)))
}

fn traced<'l>(
    root: &'l Path,
    listings: &'l RefCell<Vec<String>>,
    inner: impl Fn(&Path) -> io::Result<Names<'static>> + 'l,
) -> impl Fn(&Path) -> io::Result<Names<'static>> + 'l {
    move |path| {
        let below = path
            .strip_prefix(root)
            .expect("the walk stays below the root")
            .to_string_lossy()
            .into_owned();
        listings.borrow_mut().push(if below.is_empty() {
            ".".to_owned()
        } else {
            below
        });
        inner(path)
    }
}

fn two_faults(top: &Path) -> PathBuf {
    let lane = lane(top, false);
    for name in ["a", "b"] {
        directory(&lane.join(name));
        symlink("/dev/zero", lane.join(name).join("x")).expect("the link is made");
    }
    lane
}

fn recorded_member(name: &str, key: &str) -> Value {
    row(name)
        .get(key)
        .unwrap_or_else(|| panic!("the row {name} records {key}"))
        .clone()
}

fn strings(members: &[String]) -> Value {
    Value::Array(
        members
            .iter()
            .map(|member| Value::String(Text::from(member.as_str())))
            .collect(),
    )
}

fn unrecorded(file: &Value) -> Vec<&'static str> {
    let recorded = match file {
        Value::Object(members) => match members.iter().next() {
            Some((key, Value::Object(recorded))) if *key == "recorded" => Some(recorded),
            _ => None,
        },
        _ => None,
    };
    let held = |key: &str| match recorded.and_then(|members| members.get(key)) {
        Some(Value::String(text)) => Some(text.to_string()),
        _ => None,
    };
    let commit = held("commit").is_some_and(|commit| {
        commit.len() == 40
            && commit
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    });
    let python = held("python").is_some_and(|release| {
        release.split('.').count() >= 2
            && release
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    });
    let command = held("command").is_some_and(|command| {
        command
            .strip_prefix("python3 -I")
            .is_some_and(|body| !body.trim().is_empty())
    });
    [("commit", commit), ("python", python), ("command", command)]
        .into_iter()
        .filter_map(|(key, held)| (!held).then_some(key))
        .collect()
}

fn effective_root() -> bool {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    unsafe { libc::geteuid() == 0 }
}

fn closed(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).expect("the mode is set");
}

type Change<'c> = dyn Fn(&Path) + 'c;

#[test]
fn the_recorded_file_names_its_commit_interpreter_and_command_and_a_bare_one_is_refused() {
    assert_eq!(unrecorded(&RECORDED), Vec::<&str>::new());
    let recorded = object(object(&RECORDED).get("recorded").expect("recorded"));
    let file = |recorded: Option<Value>| {
        let mut file = Object::default();
        if let Some(recorded) = recorded {
            file.insert(Text::from("recorded"), recorded);
        }
        file.insert(Text::from("rows"), Value::Object(Object::default()));
        Value::Object(file)
    };
    let all = ["commit", "python", "command"];
    assert_eq!(unrecorded(&file(None)), all);
    assert_eq!(unrecorded(&file(Some(Value::Null))), all);
    for (key, malformed) in [
        ("commit", "6eaac84f"),
        ("python", "3.nine"),
        ("command", "python3 -I  "),
    ] {
        let mut lacking = recorded.clone();
        lacking.remove(key);
        assert_eq!(unrecorded(&file(Some(Value::Object(lacking)))), [key]);
        let mut wrong = recorded.clone();
        *wrong.get_mut(key).expect("the key is recorded") = Value::String(Text::from(malformed));
        assert_eq!(unrecorded(&file(Some(Value::Object(wrong)))), [key]);
    }
}

#[test]
fn an_absent_root_cannot_be_read_and_passes_once_it_stands() {
    let top = scratch();
    agrees("absent", &top.0.join("lane"));
    agrees("lane", &lane(&top.0, true));
}

#[test]
fn a_root_that_links_to_a_directory_is_refused_beside_the_directory_itself() {
    let top = scratch();
    let lane = lane(&top.0, true);
    let linked = top.0.join("linked");
    symlink(&lane, &linked).expect("the link is made");
    agrees("linked", &linked);
    agrees("lane", &lane);
}

#[test]
fn a_root_that_is_a_regular_file_is_refused_beside_a_directory() {
    let top = scratch();
    let root = top.0.join("lane");
    written(&root, "");
    agrees("root_file", &root);
    fs::remove_file(&root).expect("the file is removed");
    agrees("lane", &lane(&top.0, true));
}

#[test]
fn a_trailing_slash_leaves_a_linked_root_a_link() {
    let top = scratch();
    let lane = lane(&top.0, true);
    let linked = top.0.join("linked");
    symlink(&lane, &linked).expect("the link is made");
    let slashed = |path: &Path| {
        let mut bytes = path.as_os_str().to_owned();
        bytes.push("/");
        PathBuf::from(bytes)
    };
    agrees("slash_link", &slashed(&linked));
    agrees("slash_dir", &slashed(&lane));
    let mut dotted = linked.into_os_string();
    dotted.push("/.");
    agrees("slash_dot", Path::new(&dotted));
}

#[test]
fn a_file_one_byte_past_the_read_limit_is_refused_beside_one_at_the_limit() {
    for (name, size) in [("big", READ_LIMIT + 1), ("big_control", READ_LIMIT)] {
        let top = scratch();
        let lane = lane(&top.0, true);
        sparse(&lane.join("big"), size);
        agrees(name, &lane);
    }
}

#[test]
fn a_directory_sixty_five_levels_below_the_root_is_refused_beside_sixty_four() {
    let depth = usize::try_from(TREE_DEPTH).expect("the depth fits");
    for (name, levels) in [("deep", depth + 1), ("deep_control", depth - 1)] {
        let top = scratch();
        let lane = lane(&top.0, true);
        nest(lane.join("deep"), levels);
        agrees(name, &lane);
    }
    for (name, levels) in [("levels_65", depth + 1), ("levels_64", depth)] {
        let top = scratch();
        let lane = lane(&top.0, false);
        nest(lane, levels);
        agrees(name, &top.0.join("lane"));
    }
}

#[test]
fn two_entries_pass_a_budget_of_two_and_are_refused_under_a_budget_of_one() {
    let top = scratch();
    let lane = lane(&top.0, true);
    written(&lane.join("extra"), "a second entry");
    let what = what(&lane);
    judged("extra", &what, walk(&lane, &what, 1, TREE_DEPTH, &system));
    judged(
        "extra_control",
        &what,
        walk(&lane, &what, 2, TREE_DEPTH, &system),
    );
}

#[test]
fn a_wide_directory_is_taken_at_most_one_entry_past_its_budget() {
    let top = scratch();
    let wide = top.0.join("wide");
    directory(&wide);
    for index in 0..50 {
        written(&wide.join(format!("f{index}")), "");
    }
    let what = what(&wide);
    for (name, budget) in [("wide", 3), ("wide_exact", 50), ("wide_under", 49)] {
        let seen = Cell::new(0_usize);
        let outcome = walk(&wide, &what, budget, TREE_DEPTH, &counted(&seen, system));
        judged_with_count(name, &what, &seen, outcome);
    }
}

#[test]
fn the_whole_entry_budget_passes_and_one_entry_more_is_refused() {
    let top = scratch();
    let lane = lane(&top.0, true);
    let what = what(&lane);
    let budget = usize::try_from(TREE_ENTRIES).expect("the budget fits");
    for (name, count) in [("repeated", budget + 2), ("repeated_exact", budget)] {
        let seen = Cell::new(0_usize);
        let outcome = bounded(&lane, &what, &counted(&seen, repeated(count)));
        judged_with_count(name, &what, &seen, outcome);
    }
}

#[test]
fn the_count_is_refused_ahead_of_the_entry_s_type() {
    for (name, budget) in [("count_first", 0), ("count_first_control", 1)] {
        let top = scratch();
        let lane = lane(&top.0, false);
        written(&lane.join("gone"), "");
        let what = what(&lane);
        let outcome = walk(&lane, &what, budget, TREE_DEPTH, &removing("gone"));
        judged(name, &what, outcome);
    }
}

#[test]
fn an_entry_removed_behind_the_listing_has_no_readable_type() {
    let top = scratch();
    let lane = lane(&top.0, true);
    written(&lane.join("gone"), "");
    let what = what(&lane);
    judged("gone_control", &what, plain_tree(&lane, &what));
    let outcome = walk(&lane, &what, TREE_ENTRIES, TREE_DEPTH, &removing("gone"));
    judged("gone", &what, outcome);
}

#[test]
fn links_to_a_device_a_file_and_nothing_and_a_socket_are_special_beside_regular_files() {
    let top = scratch();
    let root = lane(&top.0, true);
    let run = root.join("run.txt");
    directory(&root.join("artifacts"));
    symlink("/dev/zero", &run).expect("the link is made");
    agrees("zero_link", &root);
    fs::remove_file(&run).expect("the link is removed");
    written(&run, "");
    agrees("run_control", &root);
    fs::remove_file(&run).expect("the file is removed");
    let input = root.join("artifacts/input");
    symlink(root.join("receipt.json"), &input).expect("the link is made");
    agrees("input_link", &root);
    fs::remove_file(&input).expect("the link is removed");
    written(&input, "a regular file");
    agrees("input_control", &root);

    let top = scratch();
    let root = lane(&top.0, true);
    let run = root.join("run.txt");
    symlink(top.0.join("nothing"), &run).expect("the link is made");
    agrees("dangling", &root);
    fs::remove_file(&run).expect("the link is removed");
    socket_at(&run);
    agrees("socket", &root);
    fs::remove_file(&run).expect("the socket is removed");
    written(&run, "");
    agrees("run_plain", &root);
}

#[test]
fn a_fifo_is_a_special_file() {
    let top = scratch();
    let lane = lane(&top.0, true);
    directory(&lane.join("artifacts"));
    let fifo =
        CString::new(lane.join("run.txt").as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `fifo` is a NUL-terminated path that lives across the call.
    assert_eq!(
        unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) },
        0,
        "the fifo is made"
    );
    agrees("fifo", &lane);
    fs::remove_file(lane.join("run.txt")).expect("the fifo is removed");
    written(&lane.join("run.txt"), "");
    agrees("run_control", &lane);
}

#[test]
fn a_root_of_mode_0100_cannot_be_listed_except_by_root() {
    let top = scratch();
    let by_root = effective_root();
    let lane = lane(&top.0, true);
    let what = what(&lane);
    closed(&lane, 0o100);
    let outcome = plain_tree(&lane, &what);
    closed(&lane, 0o700);
    let name = if by_root { "lane" } else { "closed_receipt" };
    judged(name, &what, outcome);
    agrees("lane", &lane);

    directory(&lane.join("artifacts"));
    symlink("/dev/zero", lane.join("run.txt")).expect("the link is made");
    closed(&lane, 0o100);
    let outcome = plain_tree(&lane, &what);
    closed(&lane, 0o700);
    judged(if by_root { "zero_link" } else { "closed" }, &what, outcome);
    agrees("zero_link", &lane);
}

#[test]
fn a_directory_gone_replaced_or_closed_before_its_listing_cannot_be_listed() {
    let removed = |path: &Path| fs::remove_dir(path).expect("the directory is removed");
    let replaced = |path: &Path| {
        removed(path);
        written(path, "");
    };
    let close = |path: &Path| closed(path, 0o100);
    let arrangements: [(&str, &Change<'_>, bool); 3] = [
        ("replaced", &replaced, false),
        ("sub_gone", &removed, false),
        ("sub_closed", &close, true),
    ];
    for (name, change, closes) in arrangements {
        let top = scratch();
        let lane = lane(&top.0, true);
        directory(&lane.join("sub"));
        let what = what(&lane);
        judged("replaced_control", &what, plain_tree(&lane, &what));
        let changing = |path: &Path| {
            if path.file_name() == Some(OsStr::new("sub")) {
                change(path);
            }
            system(path)
        };
        let outcome = walk(&lane, &what, TREE_ENTRIES, TREE_DEPTH, &changing);
        if closes {
            closed(&lane.join("sub"), 0o700);
        }
        let row = if closes && effective_root() {
            "replaced_control"
        } else {
            name
        };
        judged(row, &what, outcome);
    }
}

#[test]
fn names_are_written_by_their_repr_below_the_root() {
    let undecodable = OsStr::from_bytes(b"caf\xe9");
    for (name, entry) in [
        ("undecodable", undecodable),
        ("apostrophe", OsStr::new("it's")),
        ("assigned", OsStr::new("\u{e9}")),
        ("escaped", OsStr::new("back\\slash\nline")),
    ] {
        let top = scratch();
        let lane = lane(&top.0, true);
        symlink("/dev/zero", lane.join(entry)).expect("the link is made");
        agrees(name, &lane);
    }
    for (name, entry) in [
        ("undecodable_control", undecodable),
        ("apostrophe_control", OsStr::new("it's")),
    ] {
        let top = scratch();
        let lane = lane(&top.0, true);
        written(&lane.join(entry), "");
        agrees(name, &lane);
    }
}

/// The walk writes a code point that Unicode 13.0 leaves unassigned as it is, where the recorded
/// sentence holds its escape; the assigned code point of the row `assigned` agrees byte for byte.
#[test]
fn an_unassigned_code_point_in_a_name_is_written_as_it_is() {
    let top = scratch();
    let lane = lane(&top.0, true);
    symlink("/dev/zero", lane.join("\u{378}")).expect("the link is made");
    let what = what(&lane);
    let found = sentence(plain_tree(&lane, &what)).expect("the link is refused");
    let recorded = recorded_tail("unassigned").expect("the script refused the link");
    assert_ne!(found, format!("{what}{recorded}"));
    assert_eq!(
        found,
        format!("{what}{}", recorded.replace("\\u0378", "\u{378}"))
    );
}

#[test]
fn empty_directories_pass() {
    let top = scratch();
    let lane = lane(&top.0, false);
    agrees("empty", &lane);
    directory(&lane.join("sub"));
    agrees("empty_dir", &lane);
}

#[test]
fn the_directory_listed_last_is_walked_first() {
    let top = scratch();
    let lane = two_faults(&top.0);
    let listed: Vec<String> = fs::read_dir(&lane)
        .expect("the root lists")
        .map(|entry| {
            entry
                .expect("the root lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let Value::Array(order) = recorded_member("two_faults", "order") else {
        panic!("the row two_faults records its order");
    };
    let recorded_last = match order.last() {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("the script listed two names, not {other:?}"),
    };
    let what = what(&lane);
    let script = recorded_tail("two_faults").expect("the script refused the tree");
    let last = listed.last().expect("the root holds two names");
    assert!(script.contains(&format!("'{recorded_last}/x'")), "{script}");
    let tail = script.replace(&format!("'{recorded_last}/x'"), &format!("'{last}/x'"));
    let listings = RefCell::new(Vec::new());
    let outcome = bounded(&lane, &what, &traced(&lane, &listings, system));
    assert_eq!(sentence(outcome), Some(format!("{what}{tail}")));
    assert_eq!(*listings.borrow(), [".".to_owned(), last.clone()]);
}

fn assert_listings(name: &str, listings: &RefCell<Vec<String>>) {
    assert_eq!(
        strings(&listings.borrow()),
        recorded_member(name, "listings"),
        "the row {name}"
    );
}

#[test]
fn every_entry_of_a_listing_is_examined_before_a_directory_below_it_is_listed() {
    for (name, linked) in [("examined_first", true), ("examined_first_control", false)] {
        let top = scratch();
        let lane = lane(&top.0, false);
        directory(&lane.join("a"));
        symlink("/dev/zero", lane.join("a/inner")).expect("the link is made");
        if linked {
            symlink("/dev/zero", lane.join("b")).expect("the link is made");
        } else {
            written(&lane.join("b"), "");
        }
        let what = what(&lane);
        let listings = RefCell::new(Vec::new());
        let listing = traced(&lane, &listings, sorted);
        judged(
            name,
            &what,
            walk(&lane, &what, TREE_ENTRIES, TREE_DEPTH, &listing),
        );
        assert_listings(name, &listings);
    }
}

#[test]
fn a_directory_past_the_depth_bound_is_refused_before_it_is_listed() {
    for (name, deepest) in [("unlisted", 1), ("unlisted_control", 2)] {
        let top = scratch();
        let lane = lane(&top.0, false);
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(lane.join("a/b"))
            .expect("the directories are made");
        let listings = RefCell::new(Vec::new());
        let logged = traced(&lane, &listings, system);
        let what = what(&lane);
        judged(
            name,
            &what,
            walk(&lane, &what, TREE_ENTRIES, deepest, &logged),
        );
        assert_listings(name, &listings);
    }
}

#[test]
fn a_root_with_a_nul_byte_is_a_fault_before_any_listing() {
    assert_eq!(
        string(row("nul"), "raised").as_deref(),
        Some("ValueError: embedded null byte")
    );
    let top = scratch();
    let lane = lane(&top.0, true);
    let mut bytes = lane.as_os_str().as_bytes().to_vec();
    bytes.extend_from_slice(b"\0x");
    let named = PathBuf::from(OsStr::from_bytes(&bytes));
    let seen = Cell::new(0_usize);
    let listing = |path: &Path| {
        seen.set(seen.get() + 1);
        system(path)
    };
    let what = what(&lane);
    let refusal =
        walk(&named, &what, TREE_ENTRIES, TREE_DEPTH, &listing).expect_err("the root is refused");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence().to_string(),
        format!("{what} names a path that holds a NUL byte")
    );
    assert_eq!(seen.get(), 0);
    assert_eq!(
        walk(&lane, &what, TREE_ENTRIES, TREE_DEPTH, &listing),
        Ok(())
    );
    assert_eq!(seen.get(), 1);
}

#[test]
fn a_later_listing_takes_at_most_one_entry_past_the_budget_left() {
    let top = scratch();
    let lane = lane(&top.0, false);
    directory(&lane.join("sub"));
    for index in 0..50 {
        written(&lane.join(format!("sub/f{index}")), "");
    }
    let what = what(&lane);
    for (name, budget) in [("budget_left", 3), ("budget_left_control", 51)] {
        let seen = Cell::new(0_usize);
        let outcome = walk(&lane, &what, budget, TREE_DEPTH, &counted(&seen, system));
        judged_with_count(name, &what, &seen, outcome);
    }
}

#[test]
fn a_listing_that_fails_after_an_entry_cannot_be_listed() {
    let top = scratch();
    let lane = lane(&top.0, false);
    symlink("/dev/zero", lane.join("x")).expect("the link is made");
    let what = what(&lane);
    for (name, fails) in [("broken_listing", true), ("broken_listing_control", false)] {
        let listing = |_: &Path| -> io::Result<Names<'static>> {
            let failure = fails.then(|| Err(io::Error::from_raw_os_error(libc::EIO)));
            Ok(Box::new(
                std::iter::once(Ok(OsString::from("x"))).chain(failure),
            ))
        };
        let outcome = walk(&lane, &what, TREE_ENTRIES, TREE_DEPTH, &listing);
        judged(name, &what, outcome);
    }
}

#[test]
fn a_link_to_a_directory_below_the_root_is_refused_beside_a_directory() {
    for (name, linked) in [("dir_link", true), ("dir_link_control", false)] {
        let top = scratch();
        let lane = lane(&top.0, true);
        directory(&lane.join("artifacts"));
        if linked {
            symlink(lane.join("artifacts"), lane.join("run.txt")).expect("the link is made");
        } else {
            directory(&lane.join("run.txt"));
        }
        agrees(name, &lane);
    }
}

#[test]
fn a_device_node_is_a_special_file_beside_a_regular_file() {
    let status = fs::symlink_metadata("/dev/null").expect("/dev/null has a status");
    assert!(
        status.file_type().is_char_device(),
        "/dev/null is a character device"
    );
    let dev = Path::new("/dev");
    let what = what(dev);
    let null = |_: &Path| -> io::Result<Names<'static>> {
        Ok(Box::new(std::iter::once(Ok(OsString::from("null")))))
    };
    let outcome = walk(dev, &what, TREE_ENTRIES, TREE_DEPTH, &null);
    judged("device", &what, outcome);
    let top = scratch();
    let lane = lane(&top.0, true);
    written(&lane.join("null"), "");
    agrees("device_control", &lane);
}

#[test]
fn a_reversed_listing_walks_the_other_directory_first() {
    let top = scratch();
    let lane = two_faults(&top.0);
    let what = what(&lane);
    let listings = RefCell::new(Vec::new());
    let listing = traced(&lane, &listings, reversed);
    let outcome = walk(&lane, &what, TREE_ENTRIES, TREE_DEPTH, &listing);
    judged("two_faults_reversed", &what, outcome);
    assert_listings("two_faults_reversed", &listings);
}

#[test]
fn an_empty_root_walks_the_working_directory() {
    let listings = RefCell::new(Vec::new());
    let nothing = |path: &Path| -> io::Result<Names<'static>> {
        listings
            .borrow_mut()
            .push(path.to_string_lossy().into_owned());
        Ok(Box::new(std::iter::empty()))
    };
    let root = Path::new("");
    let what = what(root);
    let outcome = walk(root, &what, TREE_ENTRIES, TREE_DEPTH, &nothing);
    judged("empty_root", &what, outcome);
    assert_eq!(
        strings(&listings.borrow()),
        recorded_member("empty_root", "listings")
    );
}

#[test]
fn a_directory_found_last_is_walked_to_its_full_depth_first() {
    let top = scratch();
    let lane = lane(&top.0, false);
    directory(&lane.join("a"));
    symlink("/dev/zero", lane.join("a/x")).expect("the link is made");
    directory(&lane.join("b"));
    directory(&lane.join("b/c"));
    symlink("/dev/zero", lane.join("b/c/x")).expect("the link is made");
    let what = what(&lane);
    let listings = RefCell::new(Vec::new());
    let listing = traced(&lane, &listings, sorted);
    let outcome = walk(&lane, &what, TREE_ENTRIES, TREE_DEPTH, &listing);
    judged("across_levels", &what, outcome);
    assert_listings("across_levels", &listings);
}

#[test]
fn each_directory_carries_its_own_depth() {
    for (name, deepest) in [("branches", 2), ("branches_control", 1)] {
        let top = scratch();
        let lane = lane(&top.0, false);
        directory(&lane.join("a"));
        directory(&lane.join("a/c"));
        directory(&lane.join("b"));
        let what = what(&lane);
        let outcome = walk(&lane, &what, TREE_ENTRIES, deepest, &sorted);
        judged(name, &what, outcome);
    }
}

#[test]
fn a_label_that_holds_a_mark_stands_as_written() {
    let top = scratch();
    let what = Text::from("lane <error> <tree>");
    judged("absent", &what, plain_tree(&top.0.join("lane"), &what));
}

#[test]
fn a_directory_below_an_empty_root_is_listed_by_its_pure_path() {
    let listings = RefCell::new(Vec::new());
    let only_src = |path: &Path| -> io::Result<Names<'static>> {
        listings
            .borrow_mut()
            .push(path.to_string_lossy().into_owned());
        let first = path == Path::new(".");
        Ok(Box::new(
            first.then(|| Ok(OsString::from("src"))).into_iter(),
        ))
    };
    let root = Path::new("");
    let what = what(root);
    let outcome = walk(root, &what, TREE_ENTRIES, TREE_DEPTH, &only_src);
    judged("empty_root_below", &what, outcome);
    assert_listings("empty_root_below", &listings);
}

#[test]
fn the_system_listing_reads_no_name_at_its_open_and_keeps_the_native_order() {
    let top = scratch();
    let emptied = top.0.join("emptied");
    let kept = top.0.join("kept");
    directory(&emptied);
    directory(&kept);
    let names = ["m", "c", "x", "a", "q", "f", "z", "b", "k", "e"];
    for name in names {
        written(&emptied.join(name), "");
        written(&kept.join(name), "");
    }
    let listing = system(&emptied).expect("the directory lists");
    for name in names {
        fs::remove_file(emptied.join(name)).expect("the file is removed");
    }
    let after = listing.collect::<io::Result<Vec<_>>>().expect("lists");
    assert_eq!(after, Vec::<OsString>::new());
    let listed = system(&kept)
        .expect("the directory lists")
        .collect::<io::Result<Vec<_>>>()
        .expect("lists");
    let native: Vec<OsString> = fs::read_dir(&kept)
        .expect("the directory lists")
        .map(|entry| entry.expect("lists").file_name())
        .collect();
    assert_eq!(listed.len(), names.len());
    assert_eq!(listed, native);
}

#[test]
fn an_entry_refused_inside_the_budget_comes_before_the_count() {
    for (name, linked) in [
        ("count_beside_fault", true),
        ("count_beside_fault_control", false),
    ] {
        let top = scratch();
        let lane = lane(&top.0, false);
        if linked {
            symlink("/dev/zero", lane.join("a")).expect("the link is made");
        } else {
            written(&lane.join("a"), "");
        }
        written(&lane.join("b"), "");
        let what = what(&lane);
        judged(name, &what, walk(&lane, &what, 1, TREE_DEPTH, &sorted));
    }
}

#[test]
fn one_budget_counts_the_entries_of_sibling_directories_together() {
    let top = scratch();
    let lane = lane(&top.0, false);
    for name in ["a", "b"] {
        directory(&lane.join(name));
        written(&lane.join(name).join("f"), "");
    }
    let what = what(&lane);
    for (name, budget) in [("siblings", 3), ("siblings_control", 4)] {
        judged(name, &what, walk(&lane, &what, budget, TREE_DEPTH, &system));
    }
}

#[test]
fn a_regular_file_of_mode_0_passes_unopened() {
    let top = scratch();
    let lane = lane(&top.0, true);
    let receipt = lane.join("receipt.json");
    fs::set_permissions(&receipt, Permissions::from_mode(0o0)).expect("the mode is set");
    agrees("unopened", &lane);
    if !effective_root() {
        assert!(File::open(&receipt).is_err(), "an open of the file fails");
    }
}

#[test]
fn a_directory_past_the_depth_bound_and_a_link_in_one_listing_are_refused_in_its_order() {
    let top = scratch();
    let lane = lane(&top.0, false);
    directory(&lane.join("a"));
    symlink("/dev/zero", lane.join("b")).expect("the link is made");
    let what = what(&lane);
    let outcome = walk(&lane, &what, TREE_ENTRIES, 0, &sorted);
    judged("depth_beside_link", &what, outcome);
    let outcome = walk(&lane, &what, TREE_ENTRIES, 0, &reversed);
    judged("depth_beside_link_reversed", &what, outcome);
}
