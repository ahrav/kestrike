use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use super::{Opens, artifact, opened_in, printed, record, shell_word};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

/// `fs::read_dir` opens the directory it lists. Reusing `entry` for the control's file
/// distinguishes filtering by file type from filtering by name: the directory's open is still
/// queued when a file takes its name. The control opens that file and reads no byte of it, so the
/// queue holds its `IN_OPEN` and no `IN_ACCESS`.
#[test]
fn an_open_of_a_directory_is_left_out_and_an_open_of_a_file_of_its_name_is_returned() {
    let scratch = Scratch::new("opens-directories");
    let watched = scratch.0.join("watched");
    let (file, entry, plain) = (
        watched.join("file"),
        watched.join("entry"),
        scratch.0.join("plain"),
    );
    fs::create_dir_all(&entry).expect("the directories are made");
    fs::write(&file, b"read").expect("the file is written");
    fs::write(&plain, b"read").expect("the control's file is written");
    let mut opens = Opens::of(&watched);
    fs::read(&file).expect("the file reads");
    drop(fs::read_dir(&watched).expect("the watched directory lists"));
    drop(fs::read_dir(&entry).expect("the directory inside it lists"));
    fs::read(&file).expect("the file reads again");
    fs::remove_dir(&entry).expect("the directory inside is removed");
    fs::rename(&plain, &entry).expect("the control's file takes the directory's name");
    assert_eq!(opens.opened(), ["file", "file"]);
    let control = fs::File::open(&entry).expect("the control's file opens");
    assert_eq!(opens.opened(), ["entry"]);
    drop(control);
}

/// An overflow event carries the watch descriptor -1 and no name.
#[test]
fn a_read_that_holds_an_overflow_event_fails_the_case() {
    let event = |watch: i32, mask: u32, name: &[u8]| {
        let length = u32::try_from(name.len()).expect("a short name");
        let mut bytes = watch.to_ne_bytes().to_vec();
        for word in [mask, 0, length] {
            bytes.extend(word.to_ne_bytes());
        }
        bytes.extend(name);
        bytes
    };
    let mut records = event(1, libc::IN_OPEN, b"file\0\0\0\0");
    assert_eq!(opened_in(&records), ["file"]);
    records.extend(event(-1, libc::IN_Q_OVERFLOW, b""));
    let refused = std::panic::catch_unwind(|| opened_in(&records));
    let message = refused.expect_err("an overflowed queue is refused");
    assert_eq!(
        message.downcast_ref::<&str>().copied(),
        Some("the watch's queue overflowed and dropped events")
    );
}

const AWKWARD: [&str; 6] = [
    "plain",
    "it's",
    "'",
    "a \"quoted\" \\n $HOME `id` word",
    "two\nlines",
    "split\u{2028}here\u{e9}",
];

fn shell_output(script: &str) -> Vec<u8> {
    let output = Command::new("/bin/sh")
        .args(["-c", script])
        .stdin(Stdio::null())
        .output()
        .expect("the shell starts");
    assert!(
        output.status.success(),
        "{script}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn a_shell_reads_a_word_and_prints_a_line_byte_for_byte() {
    for text in AWKWARD {
        let word = shell_word(text);
        assert_eq!(
            shell_output(&format!("printf '%s' {word}")),
            text.as_bytes(),
            "{text:?}"
        );
        assert_eq!(
            shell_output(&format!("set -- {word} last; printf '%s' \"$#\"")),
            b"2",
            "{text:?} is one word"
        );
        assert_eq!(
            shell_output(&printed(text)),
            format!("{text}\n").as_bytes(),
            "{text:?}"
        );
    }
    assert_eq!(shell_word("plain"), "'plain'");
    assert_eq!(shell_word(Path::new("/a/it's")), "'/a/it'\\''s'");
}

#[test]
fn a_record_is_one_line_of_ascii_that_decodes_to_its_three_members() {
    assert_eq!(
        artifact(Path::new("/build/lister")),
        r#"{"reason":"compiler-artifact","target":{"name":"source-anchors"},"executable":"/build/lister"}"#
    );
    for name in AWKWARD {
        let executable = Path::new("/build").join(name);
        let line = record("compiler-message", "other", &executable);
        assert!(line.is_ascii(), "{line:?}");
        assert_eq!(Text::from(line.as_str()).splitlines().len(), 1, "{line:?}");
        let Ok(Value::Object(message)) = json::parse(&line) else {
            panic!("{line:?} is one JSON object");
        };
        let keys: Vec<String> = message.iter().map(|(key, _)| key.to_string()).collect();
        assert_eq!(keys, ["reason", "target", "executable"]);
        assert_eq!(
            message.get("reason"),
            Some(&Value::String(Text::from("compiler-message")))
        );
        let Some(Value::Object(target)) = message.get("target") else {
            panic!("{line:?} names a target");
        };
        assert_eq!(
            target.get("name"),
            Some(&Value::String(Text::from("other")))
        );
        let Some(Value::String(named)) = message.get("executable") else {
            panic!("{line:?} names an executable");
        };
        assert_eq!(named.to_os().as_deref(), Some(executable.as_os_str()));
    }
}
