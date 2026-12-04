use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{
    CHECK_HELP, HELP, JUDGE_HELP, SCHEDULE_HELP, Unbuffered, command, lane, usage, verdict_exit,
};
use crate::hardware_lane::ENVELOPE;
use crate::hit_gate::run_support::{
    Arranged as Campaign, EPISODE, as_object as members, counts, integer_value as integer, text,
};
use crate::hit_gate::test_support::{CANDIDATE, DIGEST, MAIN, REQUESTS, SEED, top};
use crate::hit_gate::{
    Form, Kind, MANIFEST, OBLIGATIONS, admit, campaign_id, campaign_seed, obligation_ids, render,
    schedule,
};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::paths::tests::Scratch;
use crate::python;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn string(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a string, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn utf8(value: &Value) -> String {
    string(value)
        .to_str()
        .expect("a recorded text is UTF-8")
        .to_owned()
}

fn row(name: &str) -> &'static Object {
    members(at(members(at(&RECORDED, "rows")), name))
}

fn input(name: &str) -> String {
    utf8(at(members(at(&RECORDED, "inputs")), name))
}

/// `edited` applies the recorded edits, which rename the program in the recorded usage and refusal
/// texts.
fn edited(text: &str) -> String {
    items(at(&RECORDED, "edits"))
        .iter()
        .fold(text.to_owned(), |text, edit| {
            let pair = items(edit);
            text.replace(&utf8(&pair[0]), &utf8(&pair[1]))
        })
}

/// `document_text` is the recorded manifest under the steps of the document `name`, written as
/// `json.dumps` writes it; its SHA-256 equals the recorded one.
fn document_text(name: &str) -> String {
    let document = members(at(members(at(&RECORDED, "documents")), name));
    let mut value = json::parse_unique(&input("manifest")).expect("the recorded manifest is JSON");
    for step in items(at(document, "steps")) {
        let step = items(step);
        let path: &[Value] = items(&step[1]);
        let (last, above) = path.split_last().expect("a step names a member");
        let last = string(last);
        let mut place = &mut value;
        for key in above {
            place = match (place, key) {
                (Value::Object(members), Value::String(key)) => members
                    .get_mut(
                        key.to_str()
                            .expect("a step's path above its member is UTF-8"),
                    )
                    .expect("the step's path stands"),
                (Value::Array(entries), Value::Integer(at)) => entries
                    .get_mut(
                        at.to_string()
                            .parse::<usize>()
                            .expect("an index fits a usize"),
                    )
                    .expect("the step's index stands"),
                (other, key) => panic!("a step's path crosses {other:?} at {key:?}"),
            };
        }
        let Value::Object(place) = place else {
            panic!("a step's member stands in an object");
        };
        match utf8(&step[0]).as_str() {
            "set" => place.insert(last.clone(), step[2].clone()),
            "delete" => drop(
                place
                    .remove(last.to_str().expect("a deleted member's key is UTF-8"))
                    .expect("the deleted member stands"),
            ),
            other => panic!("a step of kind {other}"),
        }
    }
    let text = json::line(&value);
    assert_eq!(
        python::hexdigest(text.as_bytes()),
        utf8(at(document, "sha256")),
        "the document {name} is written as the recorder wrote it"
    );
    text
}

fn file(path: &Path, bytes: &[u8]) {
    let mut made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    made.write_all(bytes).expect("the file is written");
    made.set_permissions(Permissions::from_mode(0o600))
        .expect("the file's mode is set");
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", io::Error::last_os_error());
    fs::set_permissions(path, Permissions::from_mode(0o600)).expect("the FIFO's mode is set");
}

/// `Arranged` holds a row's scratch directory, built from the row's steps, and the name and bytes of
/// each file that a `document`, `catalog`, `repeated` or `utf-16` step wrote.
struct Arranged {
    scratch: Scratch,
    written: Vec<(String, Vec<u8>)>,
}

impl Arranged {
    fn of(row: &Object) -> Self {
        let scratch = Scratch::new("hit-gate-command");
        let dir = scratch.0.to_str().expect("the scratch path is UTF-8");
        assert!(
            !dir.contains(['\'', '"', '\\']),
            "the recorded sentences quote the scratch path as it stands"
        );
        let mut written = Vec::new();
        for step in items(at(row, "steps")) {
            let step = items(step);
            let name = utf8(&step[1]);
            assert!(
                matches!(
                    Path::new(&name).components().collect::<Vec<_>>()[..],
                    [Component::Normal(_)]
                ),
                "the step's name {name:?} is one entry of the scratch directory"
            );
            let path = scratch.0.join(&name);
            let kind = utf8(&step[0]);
            let bytes = match kind.as_str() {
                "file" => Some(utf8(&step[2]).into_bytes()),
                "document" => Some(document_text(&utf8(&step[2])).into_bytes()),
                "catalog" => Some(input("catalog").into_bytes()),
                "utf-16" => {
                    let mut bytes = vec![0xff, 0xfe];
                    for unit in utf8(&step[2]).encode_utf16() {
                        bytes.extend(unit.to_le_bytes());
                    }
                    Some(bytes)
                }
                "repeated" => {
                    let Value::Integer(times) = &step[3] else {
                        panic!("a repeated step holds a count");
                    };
                    let times = times.to_string().parse().expect("a count fits a usize");
                    Some(utf8(&step[2]).repeat(times).into_bytes())
                }
                "link" => {
                    symlink(utf8(&step[2]).replace("{dir}", dir), &path).expect("the link is made");
                    None
                }
                "fifo" => {
                    fifo(&path);
                    None
                }
                other => panic!("a step of kind {other}"),
            };
            if let Some(bytes) = bytes {
                file(&path, &bytes);
                if kind != "file" {
                    written.push((name, bytes));
                }
            }
        }
        Self { scratch, written }
    }

    fn dir(&self) -> &str {
        self.scratch.0.to_str().expect("the scratch path is UTF-8")
    }

    /// `args` is the row's arguments with `{dir}` naming the scratch directory.
    fn args(&self, row: &Object) -> Vec<OsString> {
        let (marker, dir) = (Text::from("{dir}"), Text::from(self.dir()));
        items(at(row, "args"))
            .iter()
            .map(|arg| {
                string(arg)
                    .replace(&marker, &dir)
                    .to_os()
                    .expect("an argument encodes")
            })
            .collect()
    }

    /// `after` lists the scratch tree in the recorder's form: each entry's path, kind and detail, and for
    /// a file outside `written` its text in place of the detail's null, then its mode. A file of
    /// `written` stands as `[name, "file", null]` once it holds the bytes and the mode 0600 its step gave.
    fn after(&self) -> Value {
        let mut found = Vec::new();
        let mut pending = vec![PathBuf::new()];
        while let Some(below) = pending.pop() {
            for entry in fs::read_dir(self.scratch.0.join(&below)).expect("the directory lists") {
                let name = below.join(entry.expect("the entry lists").file_name());
                let path = self.scratch.0.join(&name);
                let shown = name.to_str().expect("a name is UTF-8").to_owned();
                let status = fs::symlink_metadata(&path).expect("the entry's status reads");
                let kind = status.file_type();
                let mode = status.permissions().mode() & 0o7777;
                let mut entry = vec![Value::String(Text::from(shown.as_str()))];
                if kind.is_symlink() {
                    let target = fs::read_link(&path).expect("the link reads");
                    let target = target
                        .to_str()
                        .expect("a target is UTF-8")
                        .replace(self.dir(), "{dir}");
                    entry.extend([text("link"), text(&target)]);
                } else if kind.is_dir() {
                    pending.push(name.clone());
                    entry.extend([text("dir"), Value::Null]);
                } else if kind.is_fifo() {
                    entry.extend([text("fifo"), Value::Null]);
                } else if let Some((_, bytes)) =
                    self.written.iter().find(|(name, _)| *name == shown)
                {
                    assert_eq!(fs::read(&path).expect("the file reads"), *bytes, "{shown}");
                    assert_eq!(mode, 0o600, "{shown}");
                    entry.extend([text("file"), Value::Null]);
                } else {
                    let bytes = fs::read(&path).expect("the file reads");
                    let read = Text::from_os(OsStr::from_bytes(&bytes)).to_string();
                    entry.extend([
                        text("file"),
                        text(&read.replace(self.dir(), "{dir}")),
                        integer(u64::from(mode)),
                    ]);
                }
                found.push(entry);
            }
        }
        found.sort_by(|left, right| string(&left[0]).cmp(string(&right[0])));
        Value::Array(found.into_iter().map(Value::Array).collect())
    }
}

fn judge_sha256() -> &'static str {
    judges::digest("hit_gate").expect("the build holds the hit gate's digest")
}

/// `expected` writes the hit gate's build-time digest in place of each `{judge_sha256}` of a recorded
/// text.
fn expected(recorded: &str) -> String {
    recorded.replace("{judge_sha256}", judge_sha256())
}

#[derive(Debug, PartialEq, Eq)]
struct Ran {
    exit: u8,
    out: String,
    err: String,
}

/// `ran_under` runs `command` over `args` with the top `top`, and writes `{dir}` for the scratch path
/// `dir` in its streams.
fn ran_under(top: &Path, args: &[OsString], dir: &str) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(top, args, &mut out, &mut err);
    let shown = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .expect("a stream's text is UTF-8")
            .replace(dir, "{dir}")
    };
    Ran {
        exit,
        out: shown(out),
        err: shown(err),
    }
}

fn ran(args: &[OsString], dir: &str) -> Ran {
    ran_under(&top(), args, dir)
}

fn recorded_ran(row: &Object) -> Ran {
    let Value::Integer(exit) = at(row, "exit") else {
        panic!("a row records its exit");
    };
    Ran {
        exit: exit.to_string().parse().expect("an exit fits a u8"),
        out: expected(&edited(&utf8(at(row, "stdout")))),
        err: expected(&edited(&utf8(at(row, "stderr")))),
    }
}

fn recorded_after(row: &Object) -> Value {
    let entries = items(at(row, "after")).iter().map(|entry| {
        let mut entry = items(entry).to_vec();
        if let [_, Value::String(kind), Value::String(read), ..] = &mut entry[..]
            && kind.to_str() == Some("file")
        {
            *read = Text::from(expected(&read.to_string()));
        }
        Value::Array(entry)
    });
    Value::Array(entries.collect())
}

fn arranged_ran(row: &Object) -> (Arranged, Ran) {
    let arranged = Arranged::of(row);
    let found = ran(&arranged.args(row), arranged.dir());
    (arranged, found)
}

fn held(name: &str) -> Ran {
    let row = row(name);
    let (arranged, found) = arranged_ran(row);
    assert_eq!(found, recorded_ran(row), "{name}");
    assert_eq!(arranged.after(), recorded_after(row), "{name}");
    found
}

/// `held_to` runs the row `name` and holds its exit, standard output and scratch tree to the recorded
/// ones, its standard error to the recorded one up to the first `split`, and its standard error whole
/// to `own`, the entry's line with `{dir}` for the scratch path.
fn held_to(name: &str, split: &str, own: &str) {
    let row = row(name);
    let (arranged, found) = arranged_ran(row);
    let recorded = recorded_ran(row);
    assert_eq!(
        (found.exit, &found.out),
        (recorded.exit, &recorded.out),
        "{name}"
    );
    let head = |err: &str| {
        err.split_once(split)
            .unwrap_or_else(|| panic!("{name}: {err:?} holds {split:?}"))
            .0
            .to_owned()
    };
    assert_eq!(head(&found.err), head(&recorded.err), "{name}");
    assert_eq!(found.err, own, "{name}");
    assert_eq!(arranged.after(), recorded_after(row), "{name}");
}

/// `apart` runs the row `name`, whose outcome is a stated difference, holds its scratch tree to the
/// recorded one and returns the entry's outcome beside the recorded script's.
fn apart(name: &str) -> (Ran, Ran) {
    let row = row(name);
    let (arranged, found) = arranged_ran(row);
    assert_eq!(arranged.after(), recorded_after(row), "{name}");
    (found, recorded_ran(row))
}

fn object_of(pairs: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

#[test]
fn the_committed_manifest_checks_and_judges_no_pass() {
    let committed = fs::read_to_string(top().join(MANIFEST)).expect("the committed manifest reads");
    assert!(
        committed == input("manifest"),
        "the committed manifest is the recorded one; the rows are recorded again where it changes"
    );
    let catalog = Scratch::new("hit-gate-catalog");
    file(&catalog.0.join("catalog.json"), input("catalog").as_bytes());
    let manifest = json::parse_unique(&committed).expect("the committed manifest is JSON");
    let qualification = members(at(members(&manifest), "qualification"));
    let obligation = at(members(at(qualification, "preservation")), "obligation");
    for path in [catalog.0.join("catalog.json"), top().join(OBLIGATIONS)] {
        let ids = obligation_ids(&path, Form::Text).expect("the catalog gives its ids");
        assert!(
            ids.contains(obligation).expect("the obligation is a text"),
            "{}: the catalog holds the preservation's obligation",
            path.display()
        );
    }
    let checked = held("check over the committed manifest in place");
    let open = json::parse_unique(&checked.out).expect("check prints JSON");
    let open = members(&open);
    assert!(
        items(at(open, "open")).contains(&text("the workload manifest declares no offered_rate"))
    );
    let judged = held("judge over the committed manifest in place");
    assert_eq!(judged.exit, 1);
    let receipt = json::parse_unique(&judged.out).expect("the receipt is JSON");
    let receipt = members(&receipt);
    assert_eq!(*at(receipt, "verdict"), text("handoff"));
    let campaign = &items(at(
        row("judge over the committed manifest in place"),
        "steps",
    ))[0];
    assert_eq!(
        *at(receipt, "campaign_sha256"),
        text(&python::hexdigest(utf8(&items(campaign)[2]).as_bytes()))
    );
    assert_eq!(*at(receipt, "judge_sha256"), text(judge_sha256()));
    for name in [
        "a campaign of an empty list over the committed manifest in place",
        "a campaign of a run whose block is true over the committed manifest in place",
    ] {
        assert_eq!(held(name).exit, 2, "{name}");
    }
    held_to(
        "a campaign of an open brace over the committed manifest in place",
        "is not JSON: ",
        "hit-gate: refused: campaign {dir}/campaign.json is not JSON: expected a key at byte 1\n",
    );
    held_to(
        "a campaign of 100000 open brackets over the committed manifest in place",
        "is not JSON: ",
        "hit-gate: refused: campaign {dir}/campaign.json is not JSON: nesting deeper than the reader takes at byte 1000\n",
    );
    let scheduled = held("schedule over the committed manifest in place");
    assert_eq!(scheduled.exit, 2, "an undeclared protocol has no schedule");
}

#[test]
fn the_schedule_command_prints_the_judges_campaign_seed_and_order() {
    let found = held("the schedule of the filled manifest");
    let filled = document_text("filled");
    let digest = Text::from(python::hexdigest(filled.as_bytes()));
    let seed = campaign_seed(&digest, &Text::from(MAIN), &Text::from(CANDIDATE))
        .expect("the seed's key is UTF-8");
    let head = object_of(vec![
        ("campaign", text(&campaign_id(seed))),
        ("seed", integer(seed)),
    ]);
    let filled = json::parse_unique(&filled).expect("the filled manifest is JSON");
    let counts = counts(members(at(members(&filled), "qualification")));
    let cell = [
        &Text::from("request-weighted"),
        &Text::from("idle"),
        &Text::from("0"),
    ];
    let positions =
        schedule(&Text::from(seed.to_string()), cell, counts).expect("the key is UTF-8");
    assert_eq!(positions.len(), 16);
    let mut expected = vec![head];
    expected.extend(positions.iter().map(|position| {
        object_of(vec![
            ("block", integer(position.block)),
            ("slot", integer(u64::from(position.slot))),
            ("repeat", integer(u64::from(position.repeat))),
            ("arm", text(position.arm.name())),
            ("null", Value::Bool(position.null)),
        ])
    }));
    let printed: String = expected
        .iter()
        .map(|line| json::line(line) + "\n")
        .collect();
    assert_eq!(
        found.out, printed,
        "each line's keys stand in the printed order"
    );
    for name in ["equal revisions", "an undeclared cell"] {
        let refused = held(name);
        assert_eq!((refused.exit, refused.out.as_str()), (2, ""), "{name}");
    }
}

#[test]
fn a_special_file_is_refused_instead_of_read() {
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(held("a campaign that is a FIFO")));
    let found = received
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("the read of the FIFO ends");
    assert_eq!(found.exit, 2);
    assert!(found.err.contains("not a regular file"), "{}", found.err);
}

#[test]
fn a_manifest_the_lane_refuses_is_refused() {
    let found = held("a manifest the lane refuses");
    assert_eq!(found.exit, 2);
    assert!(found.err.contains("top-level keys"), "{}", found.err);
}

/// `alone` gives the calling thread a file system context of its own and sets that context's umask
/// to `mask`, so the process's umask stays as it is.
fn alone(mask: u32) {
    // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds its own umask.
    let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
    assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
    // SAFETY: `umask` takes no pointer and sets the mask of the context that `unshare` gave this thread.
    unsafe { libc::umask(mask) };
}

fn mask_of(name: &str) -> u32 {
    match at(row(name), "mask") {
        Value::Integer(mask) => mask.to_string().parse().expect("a mask fits a u32"),
        other => panic!("a mask, not {other:?}"),
    }
}

#[test]
fn the_receipt_replaces_only_a_regular_file_at_the_output_path() {
    for (name, mode) in [
        ("a receipt over an earlier one under the mask 022", 0o644),
        ("a receipt over an earlier one under the mask 002", 0o664),
    ] {
        let mask = mask_of(name);
        assert_eq!(0o666 & !mask, mode, "{name}");
        let found = std::thread::spawn(move || {
            alone(mask);
            held(name)
        })
        .join()
        .expect("the row's thread ends");
        assert_eq!((found.exit, found.out.as_str()), (1, ""), "{name}");
        let after = items(at(row(name), "after"));
        let receipt = after
            .iter()
            .map(items)
            .find(|entry| utf8(&entry[0]) == "receipt.json")
            .expect("the receipt stands");
        assert_eq!(receipt[3], integer(u64::from(mode)), "{name}");
    }
    let linked = held("an output that is a link");
    assert_eq!(linked.exit, 2);
    let raised = items(at(row("an output under an absent directory"), "raised"));
    assert_eq!(
        raised.iter().map(utf8).collect::<Vec<_>>()[..2],
        ["FileNotFoundError", "ENOENT"]
    );
    held_to(
        "an output under an absent directory",
        "refused: ",
        &format!(
            "hit-gate: refused: --output '{{dir}}/no/r' is not written: the sibling's create: {}\n",
            utf8(&raised[2])
        ),
    );
    let parent = held("an output with a parent step");
    assert!(parent.err.contains("holds a `..` step"), "{}", parent.err);
}

/// `credited_run` writes run 0's receipts under the profile `hit-gate`, the hardware lane's envelope and
/// `manifest_sha256`, and returns the arrangement with the run named `r`.
fn credited_run(manifest_sha256: &str) -> (Campaign, Object) {
    let arranged = Campaign::new();
    let samples = arranged.samples_text(200, text("none"), None, &[]);
    let mut run = arranged.write_run(EPISODE, MAIN, &samples, REQUESTS, 1);
    for role in ["owner", "client"] {
        arranged.edit_receipt(EPISODE, role, |hardware| {
            let Value::Object(hardware) = hardware else {
                panic!("a receipt's hardware section is an object");
            };
            hardware.insert("profile", text("hit-gate"));
            hardware.insert("manifest_sha256", text(manifest_sha256));
        });
        let path = arranged.receipt_path(EPISODE, role);
        let mut receipt =
            json::parse_unique(&fs::read_to_string(&path).expect("the receipt reads"))
                .expect("the receipt is JSON");
        let Value::Object(members) = &mut receipt else {
            panic!("a receipt is an object");
        };
        members.insert("envelope", ENVELOPE.clone());
        fs::write(&path, json::line(&receipt)).expect("the receipt is written");
    }
    run.insert("id", text("r"));
    (arranged, run)
}

fn lane_reasons(revision: &str) -> Vec<String> {
    let (arranged, _) = credited_run(DIGEST);
    let receipts: Vec<Value> = ["owner", "client"]
        .iter()
        .map(|role| {
            let path = arranged.receipt_path(EPISODE, role);
            json::parse_unique(&fs::read_to_string(path).expect("the receipt reads"))
                .expect("the receipt is JSON")
        })
        .collect();
    let document = members(&arranged.document);
    let name = string(at(members(at(document, "qualification")), "profile"));
    let profile = at(
        members(at(document, "profiles")),
        name.to_str().expect("a profile's name is UTF-8"),
    );
    lane(
        at(document, "platforms"),
        name,
        profile,
        &receipts,
        &Text::from(DIGEST),
        &Text::from(revision),
    )
    .expect("the lane judges the receipts")
    .iter()
    .map(Text::to_string)
    .collect()
}

#[test]
fn the_real_lane_refuses_receipts_of_another_manifest() {
    let (arranged, run) = credited_run(&"e".repeat(64));
    let refusal = admit(
        &lane,
        &arranged.document,
        &Text::from(DIGEST),
        &run,
        &Text::from("r"),
        &Text::from(MAIN),
        SEED,
    )
    .expect_err("receipts of another manifest credit no run");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    let sentence = refusal.sentence().to_string();
    let reason = format!(
        "ran under manifest_sha256 '{}', not the current manifest's {DIGEST}",
        "e".repeat(64)
    );
    assert!(
        sentence.starts_with("run r is uncredited: role ") && sentence.ends_with(&reason),
        "{sentence}"
    );
}

#[test]
fn the_lane_judges_receipts_under_the_revision_the_gate_names() {
    let named = lane_reasons(CANDIDATE);
    let reason = format!("the receipts name revision ['{MAIN}'], not {CANDIDATE}");
    assert!(named.contains(&reason), "{named:?}");
    let control = lane_reasons(MAIN);
    assert!(
        control.iter().all(|reason| !reason.contains("revision")),
        "{control:?}"
    );
}

static LANE_RUN: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("lane_recorded.json")).expect("the recorded run is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded run is an object, not {other:?}"),
    }
});

fn lane_receipts(dir: &Path, label: &str, instances: [&str; 2]) -> Value {
    let place = dir.to_str().expect("the scratch path is UTF-8");
    let mut paths = Vec::new();
    for ((role, receipt), instance) in ["owner", "client"]
        .into_iter()
        .zip(items(at(&LANE_RUN, "receipts")))
        .zip(instances)
    {
        let placed = json::line(receipt).replace("@scratch@", place);
        let mut receipt = json::parse_unique(&placed).expect("the placed receipt is JSON");
        let Value::Object(members) = &mut receipt else {
            panic!("a receipt is an object");
        };
        let Some(Value::Object(hardware)) = members.get_mut("hardware") else {
            panic!("a receipt holds its hardware section");
        };
        let Some(Value::Object(host)) = hardware.get_mut("host") else {
            panic!("a hardware section holds its host");
        };
        host.insert("instance", text(instance));
        let path = dir.join(format!("{label}-{role}.json"));
        file(&path, json::line(&receipt).as_bytes());
        paths.push(text(path.to_str().expect("the scratch path is UTF-8")));
    }
    Value::Array(paths)
}

#[test]
fn the_real_lane_admits_two_receipts_the_hardware_lane_wrote_once_its_roles_name_two_hosts() {
    let manifest = utf8(at(&LANE_RUN, "manifest"));
    let digest = python::hexdigest(manifest.as_bytes());
    let receipts = items(at(&LANE_RUN, "receipts"));
    for receipt in receipts {
        let hardware = members(at(members(receipt), "hardware"));
        assert_eq!(utf8(at(hardware, "manifest_sha256")), digest);
    }
    let document = json::parse_unique(&manifest).expect("the recorded manifest is JSON");
    let row = string(at(
        members(at(
            members(at(members(&receipts[0]), "hardware")),
            "platform",
        )),
        "row",
    ));
    let devices = members(at(
        members(at(
            members(at(
                members(at(members(&document), "platforms")),
                &row.to_string(),
            )),
            "envelope",
        )),
        "devices",
    ));
    let [(function, _)] = devices.iter().collect::<Vec<_>>()[..] else {
        panic!("the recorded row's envelope names one device");
    };
    let functions = Value::Array(vec![Value::Array(vec![Value::String(function.clone())])]);
    let scratch = Scratch::new("hit-gate-lane");
    let samples = utf8(at(&LANE_RUN, "samples"));
    file(&scratch.0.join("run.samples"), samples.as_bytes());
    let revision = string(at(&LANE_RUN, "revision"));
    let (digest, id) = (Text::from(digest.as_str()), Text::from("gate-1"));
    let shared = object_of(vec![
        (
            "receipts",
            lane_receipts(&scratch.0, "shared", ["i-one", "i-one"]),
        ),
        ("workload", text("request-weighted")),
    ]);
    let refusal = admit(
        &lane,
        &document,
        &digest,
        members(&shared),
        &id,
        revision,
        7,
    )
    .expect_err("roles on one instance give no run of a remote client");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    let sentence = refusal.sentence().to_string();
    assert!(
        sentence.contains("roles share the host 'i-one'"),
        "{sentence}"
    );
    let apart = object_of(vec![
        (
            "receipts",
            lane_receipts(&scratch.0, "apart", ["i-owner", "i-client"]),
        ),
        ("workload", text("request-weighted")),
    ]);
    let run = admit(&lane, &document, &digest, members(&apart), &id, revision, 7)
        .expect("the lane's run is admitted");
    assert_eq!(
        run.file(),
        &Text::from(python::hexdigest(samples.as_bytes()))
    );
    assert_eq!(run.samples().len(), 5);
    for (role, instance, volumes, address) in [
        ("owner", "i-owner", text("vol-0abc"), "10.0.1.5"),
        ("client", "i-client", Value::Null, "10.0.1.7"),
    ] {
        let expected = object_of(vec![
            ("instance", text(instance)),
            ("functions", functions.clone()),
            ("volumes", Value::Array(vec![volumes])),
            ("address", text(address)),
        ]);
        assert_eq!(run.identity_of(&text(role)), Some(&expected), "{role}");
    }
}

/// The declared publish cell of the same manifest is the control.
#[test]
fn an_undeclared_cell_is_refused_beside_a_declared_one() {
    let refused = held("an undeclared cell");
    assert_eq!(
        refused.err,
        "hit-gate: refused: the qualification declares no cell ('request-weighted', 'publish', 30)\n"
    );
    let phase = held("a declared share under another phase");
    assert_eq!(
        phase.err,
        "hit-gate: refused: the qualification declares no cell ('request-weighted', 'idle', 100)\n"
    );
    let declared = held("a declared publish cell");
    assert_eq!((declared.exit, declared.out.lines().count()), (0, 17));
}

#[test]
fn revisions_that_are_not_distinct_are_refused_beside_distinct_ones() {
    for name in ["equal revisions", "an empty candidate"] {
        let refused = held(name);
        assert_eq!(
            (refused.exit, refused.out.as_str(), refused.err.as_str()),
            (
                2,
                "",
                "hit-gate: refused: the schedule needs distinct main and candidate revisions\n"
            ),
            "{name}"
        );
    }
    assert_eq!(held("the schedule of the filled manifest").exit, 0);
}

/// The committed manifest passes the check and declares no counts; the control declares its three
/// counts.
#[test]
fn a_protocol_without_counts_is_refused_beside_declared_counts() {
    for name in [
        "undeclared counts",
        "one undeclared count",
        "undeclared null blocks alone",
        "undeclared repeats alone",
    ] {
        let refused = held(name);
        assert_eq!(
            (refused.exit, refused.out.as_str(), refused.err.as_str()),
            (
                2,
                "",
                "hit-gate: refused: the protocol declares no block or repeat counts\n"
            ),
            "{name}"
        );
    }
    let declared = held("declared counts");
    assert_eq!((declared.exit, declared.out.lines().count()), (0, 57));
}

/// Each row meets two or three refusals, and its recorded line names the first of the order check,
/// cell, revisions, counts.
#[test]
fn the_schedule_refusals_come_in_the_scripts_order() {
    for name in [
        "a refused check ahead of an undeclared cell",
        "an undeclared cell ahead of equal revisions and undeclared counts",
        "equal revisions ahead of undeclared counts",
    ] {
        assert_eq!(held(name).exit, 2, "{name}");
    }
    let campaign = held("a refused campaign ahead of a refused check");
    assert!(
        campaign.err.contains("the campaign is not an object"),
        "{}",
        campaign.err
    );
    let checked = held("a refused check ahead of a well-shaped campaign");
    assert!(checked.err.contains("p90_ms over 1.0"), "{}", checked.err);
    let cell = held("an undeclared cell over the committed manifest");
    assert!(cell.err.contains("declares no cell"), "{}", cell.err);
}

#[test]
fn a_share_is_read_as_python_3_9_reads_an_integer_text() {
    for name in [
        "a share of 4300 digits",
        "a negative share",
        "a share of 30 digits",
    ] {
        let found = held(name);
        assert!(
            found
                .err
                .starts_with("hit-gate: refused: the qualification declares no cell"),
            "{name}: {}",
            found.err
        );
    }
    assert!(
        held("a share of 4300 digits")
            .err
            .contains(&format!(", {})\n", "1".repeat(4300)))
    );
    let over = held("a share of 4301 digits");
    assert!(over.err.starts_with(usage(SCHEDULE_HELP)), "{}", over.err);
    for name in [
        "a share with a sign, an underscore and spaces",
        "a share with leading zeros",
        "a share of minus zero",
        "a share of Arabic-Indic digits",
    ] {
        assert_eq!(held(name).exit, 0, "{name}");
    }
}

/// The reader reads `-` and a non-ASCII decimal digit as a value, as the script's parser does: the
/// entry refuses the cell of the share -5 and schedules the main revision `-٥` with the recorded text.
#[test]
fn a_hyphen_and_a_non_ascii_digit_is_the_value_the_script_reads() {
    assert_eq!(
        held("a negative share of an Arabic-Indic digit").err,
        "hit-gate: refused: the qualification declares no cell ('request-weighted', 'publish', -5)\n"
    );
    let main = held("a main revision of minus an Arabic-Indic digit");
    assert_eq!((main.exit, main.out.lines().count()), (0, 17));
}

#[test]
fn help_at_both_levels_prints_the_recorded_text() {
    for name in [
        "help",
        "long help",
        "help of check",
        "help of schedule",
        "help of judge",
        "help ahead of a refused manifest",
    ] {
        let found = held(name);
        assert_eq!((found.exit, found.err.as_str()), (0, ""), "{name}");
    }
    let refused = held("check over a manifest that is a directory");
    assert!(
        refused.err.contains("is not a regular file"),
        "{}",
        refused.err
    );
}

#[test]
fn the_usage_and_help_texts_are_the_recorded_ones() {
    for (name, usage, help) in [
        (
            "help",
            "usage: hit-gate [-h] {check,schedule,judge} ...",
            HELP,
        ),
        (
            "help of check",
            "usage: hit-gate check [-h] [--manifest MANIFEST] [--obligations OBLIGATIONS]",
            CHECK_HELP,
        ),
        ("help of schedule", usage(SCHEDULE_HELP), SCHEDULE_HELP),
        ("help of judge", usage(JUDGE_HELP), JUDGE_HELP),
    ] {
        assert_eq!(help, recorded_ran(row(name)).out, "{name}");
        assert_eq!(super::usage(help), usage, "{name}");
    }
}

#[test]
fn a_usage_fault_is_the_readers_and_comes_ahead_of_every_read() {
    for name in [
        "no command word",
        "an unknown command word",
        "a missing required option of schedule",
        "a missing campaign",
        "schedule with no options",
        "an unrecognized option",
        "an ambiguous prefix",
        "a share that is no integer over a refused manifest",
    ] {
        let found = held(name);
        assert_eq!((found.exit, found.out.as_str()), (2, ""), "{name}");
        assert!(found.err.starts_with("usage: hit-gate "), "{name}");
    }
    assert_eq!(held("unique prefixes").exit, 0);
    let manifest = held("a share of zero over a refused manifest");
    assert!(
        manifest.err.contains("is not a regular file"),
        "{}",
        manifest.err
    );
}

#[test]
fn a_refused_manifest_catalog_or_campaign_is_the_refusal_line_alone() {
    for name in [
        "a manifest that is a directory, with a catalog that is one",
        "a catalog that is a directory",
        "a refused catalog in judge",
        "a refused catalog ahead of an absent campaign",
    ] {
        let found = held(name);
        assert_eq!((found.exit, found.out.as_str()), (2, ""), "{name}");
    }
    held_to(
        "an absent manifest",
        "is unreadable: ",
        "hit-gate: refused: manifest '{dir}/absent' is unreadable: No such file or directory\n",
    );
    held_to(
        "a catalog that is no JSON",
        "is not JSON: ",
        "hit-gate: refused: catalog {dir}/catalog.json is not JSON: expected a key at byte 1\n",
    );
    held_to(
        "an absent campaign",
        "is unreadable: ",
        "hit-gate: refused: campaign '{dir}/campaign.json' is unreadable: No such file or directory\n",
    );
    assert_eq!(held("check over the filled manifest").exit, 0);
}

#[test]
fn an_empty_output_prints_the_receipt_and_creates_no_file() {
    let empty = held("an empty output");
    let printed = held("a receipt on standard output");
    assert_eq!((empty.exit, &empty.out), (1, &printed.out));
    let row = row("an empty output");
    assert!(
        items(at(row, "after"))
            .iter()
            .all(|entry| utf8(&items(entry)[0]) != "receipt.json")
    );
    let arranged = Arranged::of(row);
    let mut args = arranged.args(row);
    *args.last_mut().expect("the row names an output") =
        OsString::from(format!("{}/receipt.json", arranged.dir()));
    let named = ran(&args, arranged.dir());
    assert_eq!((named.exit, named.out.as_str()), (1, ""));
    let written =
        fs::read_to_string(arranged.scratch.0.join("receipt.json")).expect("the receipt stands");
    assert_eq!(written, printed.out);
}

/// The control shows the output path refused alone, so the campaign's refusal comes first.
#[test]
fn a_refused_campaign_comes_ahead_of_a_refused_output() {
    let found = held("a refused campaign ahead of a refused output");
    assert!(
        found.err.contains("the campaign is not an object"),
        "{}",
        found.err
    );
    let control = held("an output with a parent step");
    assert!(control.err.contains("--output"), "{}", control.err);
}

#[test]
fn a_revision_that_is_no_utf8_is_a_fault_the_entry_words() {
    held_to(
        "a main revision that is no UTF-8",
        "refused: ",
        "hit-gate: refused: the campaign seed's key holds a lone surrogate, which has no UTF-8 form\n",
    );
}

#[test]
fn the_verdict_pass_exits_0_and_every_other_verdict_exits_1() {
    for (verdict, exit) in [
        ("pass", 0),
        ("handoff", 1),
        ("inconclusive", 1),
        ("fail", 1),
    ] {
        let receipt = object_of(vec![("verdict", text(verdict))]);
        assert_eq!(verdict_exit(&receipt), exit, "{verdict}");
    }
}

/// `Failing` returns its error from each write, or from each flush where `at_flush` holds.
struct Failing {
    at_flush: bool,
}

impl Write for Failing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.at_flush {
            Ok(bytes.len())
        } else {
            Err(io::Error::other("the stream refuses"))
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.at_flush {
            Err(io::Error::other("the stream refuses"))
        } else {
            Ok(())
        }
    }
}

#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let name = "check over the filled manifest";
    let arranged = Arranged::of(row(name));
    let args = arranged.args(row(name));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(command(&top(), &args, &mut out, &mut err), 0);
    for at_flush in [false, true] {
        let mut err = Vec::new();
        let exit = command(&top(), &args, &mut Failing { at_flush }, &mut err);
        assert_eq!(
            (exit, String::from_utf8(err).expect("UTF-8")),
            (
                120,
                "hit-gate: standard output: the stream refuses\n".to_owned()
            ),
            "{at_flush}"
        );
        let help = [OsString::from("-h")];
        assert_eq!(
            command(&top(), &help, &mut Failing { at_flush }, &mut Vec::new()),
            120
        );
        let unknown = [OsString::from("report")];
        assert_eq!(
            command(&top(), &unknown, &mut Vec::new(), &mut Failing { at_flush }),
            120
        );
        let refused = row("equal revisions");
        let arranged = Arranged::of(refused);
        let mut out = Vec::new();
        let exit = command(
            &top(),
            &arranged.args(refused),
            &mut out,
            &mut Failing { at_flush },
        );
        assert_eq!((exit, out.len()), (120, 0), "{at_flush}");
    }
}

/// The script prints the campaign line and then faults where the cell's key holds a lone surrogate;
/// the entry builds every position first, so its fault leaves standard output empty.
#[test]
fn a_fault_in_the_schedule_prints_no_line() {
    let (found, recorded) = apart("a declared workload that is a lone surrogate");
    assert!(recorded.out.starts_with("{\"campaign\": \"hit-gate-"));
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: the schedule's key of the cell holds a lone surrogate, which has no UTF-8 form\n".to_owned(),
        }
    );
}

/// `Text::repr` writes a code point that Unicode 13.0 leaves unassigned as it is, where Python 3.9
/// writes its escape.
#[test]
fn an_unassigned_code_point_is_written_as_it_is() {
    held_to(
        "a workload of an unassigned code point",
        "cell (",
        "hit-gate: refused: the qualification declares no cell ('\u{378}', 'idle', 0)\n",
    );
    held_to(
        "a share of an unassigned code point",
        "invalid int value: ",
        &format!(
            "{}\nhit-gate schedule: error: argument --permille: invalid int value: '\u{378}'\n",
            usage(SCHEDULE_HELP)
        ),
    );
    held_to(
        "an unknown command word of an unassigned code point",
        "invalid choice: ",
        &format!(
            "{}\nhit-gate: error: argument command: invalid choice: '\u{378}' (choose from 'check', 'schedule', 'judge')\n",
            usage(HELP)
        ),
    );
    for (name, help, tool) in [
        (
            "an attachment to -h of an unassigned code point",
            HELP,
            "hit-gate",
        ),
        (
            "an attachment to -h of an unassigned code point after a word",
            CHECK_HELP,
            "hit-gate check",
        ),
    ] {
        held_to(
            name,
            "explicit argument ",
            &format!(
                "{}\n{tool}: error: argument -h/--help: ignored explicit argument '\u{378}'\n",
                usage(help)
            ),
        );
    }
}

/// The library's JSON reader takes UTF-8 alone and reads a campaign nested up to `json::MAX_DEPTH`
/// levels. The script accepts UTF-16 and refuses the campaign nested 995 levels deep. The nested
/// campaign produces the receipt of the campaign without its `note`, with `campaign_sha256` the digest
/// of the nested campaign's bytes.
#[test]
fn a_campaign_the_two_readers_read_apart_gives_the_entrys_outcome() {
    let (found, recorded) = apart("a campaign in UTF-16");
    assert_eq!(recorded.exit, 1);
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: campaign {dir}/campaign.json is not JSON: the bytes are not UTF-8 from byte 0\n".to_owned(),
        }
    );
    let name = "a campaign nested 995 levels";
    let (found, recorded) = apart(name);
    assert_eq!(recorded.exit, 2);
    let campaign = &items(at(row(name), "steps"))
        .iter()
        .map(items)
        .find(|step| utf8(&step[1]) == "campaign.json")
        .expect("the row writes its campaign")[2];
    let shallow = recorded_ran(row("a receipt on standard output"));
    let mut receipt = json::parse_unique(&shallow.out).expect("the receipt is JSON");
    let Value::Object(members) = &mut receipt else {
        panic!("a receipt is an object");
    };
    members.insert(
        "campaign_sha256",
        text(&python::hexdigest(utf8(campaign).as_bytes())),
    );
    assert_eq!(
        found,
        Ran {
            exit: 1,
            out: render(&receipt),
            err: String::new(),
        }
    );
}

#[test]
fn arguments_the_shared_reader_reads_otherwise_give_the_entrys_outcome() {
    let (found, recorded) = apart("a main revision that is the end marker");
    assert_eq!((recorded.exit, found.exit, found.err.as_str()), (2, 0, ""));
    assert_eq!(found.out.lines().count(), 17);
    for (name, help, tool) in [
        ("an empty attachment to -h", HELP, "hit-gate"),
        (
            "an empty attachment to -h after a word",
            CHECK_HELP,
            "hit-gate check",
        ),
    ] {
        let (found, recorded) = apart(name);
        assert_eq!(at(row(name), "uncaught"), &text("IndexError"), "{name}");
        assert_eq!(recorded.exit, 1, "{name}");
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: format!(
                    "{}\n{tool}: error: argument -h/--help: ignored explicit argument ''\n",
                    usage(help)
                ),
            },
            "{name}"
        );
    }
    assert_eq!(held("an empty attachment to --help").exit, 2);
}

/// The hit gate's check reads a case's `witnesses` as a list alone, and a run's id formats the plain
/// fields alone. The script iterates a `witnesses` object and applies a field's format specification
/// to its value.
#[test]
fn rules_the_library_holds_otherwise_give_the_entrys_outcome() {
    let (found, recorded) = apart("check over a witness object");
    assert_eq!(recorded.exit, 0);
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: profile.roles[1].cases[0].witnesses is no list: dict\n"
                .to_owned(),
        }
    );
    let (found, recorded) = apart("a run identity with a format specification");
    assert_eq!(recorded.exit, 1);
    assert_eq!((found.exit, found.out.as_str()), (2, ""));
    assert!(
        found.err.starts_with(
            "hit-gate: refused: qualification.interface.run_identity holds a format specification"
        ),
        "{}",
        found.err
    );
}

#[test]
fn a_scheduled_campaign_reaches_the_real_lane_through_the_entry() {
    let found = held("a scheduled campaign without receipts");
    assert_eq!(found.exit, 1);
    assert!(
        found.out.contains("role owner has 0 receipts"),
        "{}",
        found.out
    );
}

#[test]
fn a_receipt_written_to_its_output_writes_nothing_to_standard_output() {
    let name = "a receipt over an earlier one under the mask 022";
    let row = row(name);
    for at_flush in [false, true] {
        let arranged = Arranged::of(row);
        let mut err = Vec::new();
        let exit = command(
            &top(),
            &arranged.args(row),
            &mut Failing { at_flush },
            &mut err,
        );
        assert_eq!((exit, err.len()), (1, 0), "{at_flush}");
        let written = fs::read_to_string(arranged.scratch.0.join("receipt.json"))
            .expect("the receipt stands");
        assert!(written.contains("\"verdict\": \"handoff\""), "{written}");
    }
}

/// `top` and the thread's working directory are distinct directories: the bare names resolve in the
/// working directory, and `top` stays empty.
#[test]
fn bare_names_are_read_and_written_in_the_working_directory() {
    let name = "bare names in the working directory";
    let row = row(name);
    assert_eq!(*at(row, "cwd"), Value::Bool(true));
    let arranged = Arranged::of(row);
    let empty = Scratch::new("hit-gate-top");
    let (args, dir) = (arranged.args(row), arranged.dir().to_owned());
    let (cwd, top) = (arranged.scratch.0.clone(), empty.0.clone());
    let found = std::thread::spawn(move || {
        alone(mask_of(name));
        std::env::set_current_dir(&cwd).expect("the thread enters the scratch directory");
        ran_under(&top, &args, &dir)
    })
    .join()
    .expect("the row's thread ends");
    assert_eq!(found, recorded_ran(row));
    assert_eq!(arranged.after(), recorded_after(row));
    assert_eq!(
        fs::read_dir(&empty.0).expect("the top lists").count(),
        0,
        "the top stays empty"
    );
}

/// `--output=--` prints the receipt to standard output and leaves the working directory unchanged.
/// The control `--output=receipt.json` writes the receipt in the working directory.
#[test]
fn an_output_of_the_end_marker_prints_the_receipt() {
    for (name, file) in [
        ("an output of the end marker", None),
        ("an output of a plain name", Some("receipt.json")),
    ] {
        let row = row(name);
        assert_eq!(*at(row, "cwd"), Value::Bool(true), "{name}");
        let arranged = Arranged::of(row);
        let (args, dir) = (arranged.args(row), arranged.dir().to_owned());
        let cwd = arranged.scratch.0.clone();
        let found = std::thread::spawn(move || {
            alone(mask_of(name));
            std::env::set_current_dir(&cwd).expect("the thread enters the scratch directory");
            ran(&args, &dir)
        })
        .join()
        .expect("the row's thread ends");
        assert_eq!(found, recorded_ran(row), "{name}");
        assert_eq!(arranged.after(), recorded_after(row), "{name}");
        assert!(!arranged.scratch.0.join("--").exists(), "{name}");
        assert_eq!(
            file.is_some_and(|file| arranged.scratch.0.join(file).exists()),
            file.is_some(),
            "{name}"
        );
        assert_eq!(found.out.is_empty(), file.is_some(), "{name}");
    }
}

#[test]
fn a_standard_stream_opened_for_reading_fails_its_write_with_120() {
    let read_only = fs::File::open("/dev/null").expect("the null device opens for reading");
    let writable = OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("the null device opens for writing");
    let help = [OsString::from("-h")];
    let mut err = Vec::new();
    let exit = command(&top(), &help, &mut Unbuffered(read_only.as_fd()), &mut err);
    assert_eq!(
        (exit, String::from_utf8(err).expect("UTF-8")),
        (
            120,
            "hit-gate: standard output: Bad file descriptor (os error 9)\n".to_owned()
        )
    );
    let mut err = Vec::new();
    assert_eq!(
        command(&top(), &help, &mut Unbuffered(writable.as_fd()), &mut err),
        0
    );
    assert!(err.is_empty());
    let unknown = [OsString::from("report")];
    let mut out = Vec::new();
    assert_eq!(
        command(
            &top(),
            &unknown,
            &mut out,
            &mut Unbuffered(read_only.as_fd())
        ),
        120
    );
    assert_eq!(
        command(
            &top(),
            &unknown,
            &mut out,
            &mut Unbuffered(writable.as_fd())
        ),
        2
    );
    assert!(out.is_empty());
}
