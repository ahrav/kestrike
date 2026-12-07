//! These tests check the readers and value rules of `shared` against rows from
//! `shapes_recorded.json`. The tests use the name of each file row to set up its entry in a scratch
//! directory.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::Path;

use super::shared::{
    READ_DEPTH, READ_LIMIT, Unread, bounded_read, dict_of, nonblank, positive, read_json, same_json,
};
use super::test_support::{ascii_or_utf8, field, items, object, recorded_rows};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

fn args(row: &Value) -> &[Value] {
    items(field(row, "args"))
}

fn case(row: &Value) -> &str {
    ascii_or_utf8(field(row, "case"))
}

fn returned(row: &Value) -> Option<&Value> {
    object(row).get("returned")
}

fn message(row: &Value) -> &str {
    ascii_or_utf8(field(row, "message"))
}

fn byte(value: &Value) -> u8 {
    json::line(value).parse().expect("a byte")
}

#[test]
fn same_json_holds_only_for_one_value_of_one_type_at_every_level() {
    let rows = recorded_rows("same_json");
    assert_eq!(rows.len(), 63);
    for row in rows {
        let [left, right] = args(row) else {
            panic!("{}: two arguments", case(row))
        };
        let Some(Value::Bool(same)) = returned(row) else {
            panic!("{}: a boolean", case(row))
        };
        assert_eq!(same_json(left, right), *same, "{}", case(row));
    }
}

#[test]
fn each_predicate_takes_its_kind_alone() {
    let mut counted = 0;
    for (function, rule) in [
        ("nonblank", nonblank as fn(&Value) -> bool),
        ("positive", positive),
    ] {
        for row in recorded_rows(function) {
            let Some(Value::Bool(holds)) = returned(row) else {
                panic!("{}: a boolean", case(row))
            };
            assert_eq!(rule(&args(row)[0]), *holds, "{}", case(row));
            counted += 1;
        }
    }
    for row in recorded_rows("dict_of") {
        let wanted = returned(row).expect("dict_of returns");
        let got = Value::Object(dict_of(&args(row)[0]).into_owned());
        assert_eq!(json::line(&got), json::line(wanted), "{}", case(row));
        counted += 1;
    }
    assert_eq!(counted, 50);
}

fn private_dir(path: &Path) {
    DirBuilder::new().mode(0o700).create(path).unwrap();
}

/// `place` writes a file of the row's `text` or `bytes`, makes a directory of mode 0700, or makes a
/// symlink to the target named by `link`. For an `absent` entry, `place` leaves `path` unchanged.
fn place(path: &Path, spec: &Value) {
    let spec = object(spec);
    if let Some(text) = spec.get("text") {
        let Value::String(text) = text else {
            panic!("a text")
        };
        fs::write(path, text.to_str().expect("UTF-8 text")).unwrap();
    } else if let Some(bytes) = spec.get("bytes") {
        fs::write(path, items(bytes).iter().map(byte).collect::<Vec<_>>()).unwrap();
    } else if spec.get("directory").is_some() {
        private_dir(path);
    } else if let Some(target) = spec.get("link") {
        symlink(ascii_or_utf8(target), path).unwrap();
    } else {
        assert!(spec.get("absent").is_some(), "a known kind of file");
    }
}

fn sentence(result: Result<Value, super::shared::Crash>) -> String {
    let crash = result.expect_err("a crash");
    crash.sentence().to_str().expect("UTF-8").to_owned()
}

#[test]
fn a_file_that_cannot_be_read_is_a_crash_that_names_it() {
    let scratch = Scratch::new("read-json");
    fs::write(scratch.0.join("target.json"), "{\"x\": 1}").unwrap();
    let rows = recorded_rows("read_json");
    assert_eq!(rows.len(), 26);
    for row in rows {
        let name = ascii_or_utf8(&args(row)[0]);
        let path = scratch.0.join(name);
        place(&path, field(row, "file"));
        let shown = Text::from_os(path.as_os_str());
        let prefix = format!("unreadable {shown}: ");
        let got = read_json(&path);
        let Some(wanted) = returned(row) else {
            let reason = sentence(got);
            let reason = reason
                .strip_prefix(&prefix)
                .expect("the crash names the path");
            let script = message(row)
                .strip_prefix(&format!("unreadable {name}: "))
                .unwrap();
            if let "FileNotFoundError" | "IsADirectoryError" = ascii_or_utf8(field(row, "cause")) {
                let named = script.replace(&format!("'{name}'"), &shown.repr());
                assert_eq!(reason, named, "{}", case(row));
            }
            continue;
        };
        if super::shared::depth(wanted) > READ_DEPTH {
            let deep = format!("{prefix}it nests deeper than {READ_DEPTH} levels");
            assert_eq!(sentence(got), deep, "{}", case(row));
        } else {
            let value = got.unwrap_or_else(|crash| panic!("{}: {crash}", case(row)));
            assert_eq!(json::line(&value), json::line(wanted), "{}", case(row));
        }
    }
}

#[test]
fn a_file_over_the_read_limit_is_a_crash_and_one_at_the_limit_is_decoded() {
    let scratch = Scratch::new("read-limit");
    let path = scratch.0.join("sparse.json");
    let file = File::create(&path).unwrap();
    let prefix = format!("unreadable {}: ", path.display());
    file.set_len(READ_LIMIT).unwrap();
    let at_limit = sentence(read_json(&path));
    assert_eq!(at_limit, format!("{prefix}expected a value at byte 0"));
    file.set_len(READ_LIMIT + 1).unwrap();
    let over = sentence(read_json(&path));
    assert_eq!(over, format!("{prefix}it holds more than 1073741824 bytes"));
}

#[cfg(target_os = "linux")]
#[test]
fn the_read_limit_is_the_hit_gates() {
    assert_eq!(READ_LIMIT, crate::hit_gate::READ_LIMIT);
}

#[test]
fn a_bounded_read_refuses_what_is_no_regular_file_or_holds_more() {
    let scratch = Scratch::new("bounded-read");
    let rows = recorded_rows("bounded_read");
    assert_eq!(rows.len(), 8);
    for row in rows {
        let [name, limit] = args(row) else {
            panic!("{}: a name and a limit", case(row))
        };
        let (name, limit) = (ascii_or_utf8(name), json::line(limit).parse().unwrap());
        let spec = field(row, "file");
        let path = if name.starts_with('/') {
            Path::new(name).to_path_buf()
        } else {
            scratch.0.join(name)
        };
        let mut options = OpenOptions::new();
        options.read(true);
        if object(spec)
            .get("text")
            .or(object(spec).get("bytes"))
            .is_some()
        {
            place(&path, spec);
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        } else if object(spec).get("directory").is_some() {
            place(&path, spec);
        }
        let got = bounded_read(options.open(&path).unwrap(), limit);
        match (returned(row), object(row).get("raised").map(ascii_or_utf8)) {
            (Some(bytes), _) => {
                let bytes: Vec<u8> = items(bytes).iter().map(byte).collect();
                assert_eq!(got, Ok(bytes), "{}", case(row));
            }
            (None, Some("ValueError")) => {
                assert_eq!(
                    got,
                    Err(Unread::Refused(message(row).into())),
                    "{}",
                    case(row)
                );
            }
            (None, Some("IsADirectoryError")) => {
                let ours = "[Errno 21] Is a directory";
                assert_eq!(got, Err(Unread::System(ours.into())), "{}", case(row));
                let number = message(row).strip_prefix(ours).unwrap().strip_prefix(": ");
                assert!(
                    number.is_some_and(|n| n.parse::<u32>().is_ok()),
                    "{}",
                    case(row)
                );
            }
            (None, raised) => panic!("{}: {raised:?}", case(row)),
        }
    }
}
